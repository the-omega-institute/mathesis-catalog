#!/usr/bin/env ruby
# Fallback when actionlint is unavailable: parse YAML, validate controls and bash -n each run block.
require 'yaml'
require 'tempfile'
require 'open3'
require 'json'
require 'rbconfig'
workflow = YAML.load_file('.github/workflows/publish.yml')
triggers = workflow['on'] || workflow[true] # YAML 1.1 treats "on" as a boolean.
raise 'hourly + manual triggers required' unless triggers['schedule'] == [{'cron' => '23 * * * *'}] && triggers.key?('workflow_dispatch')
raise 'selected material recovery must be an optional manual input' unless
  triggers.dig('workflow_dispatch', 'inputs', 'material_key') == {
    'description' => 'Recover only this existing material job after normal publication; skip whole-paper work (empty keeps the ordinary queue)',
    'type' => 'string', 'default' => ''
  }
raise 'excess workflow permissions' unless workflow['permissions'] == {'contents' => 'read'}
raise 'overlapping runs allowed' unless workflow['concurrency']['cancel-in-progress'] == false
publisher = workflow.fetch('jobs').fetch('publish')
# https://docs.github.com/en/actions/reference/workflows-and-actions/contexts#context-availability
# jobs.<job_id>.env excludes runner; the first step exports the existing path
# at execution time, before checkout and every native control caller.
raise 'runner path belongs in a step, not job env' if publisher.fetch('env', {}).key?('MATHESIS_LAYER_CONTROL')
layer_setup = publisher.fetch('steps').first
raise 'native layer setup must run before checkout' unless layer_setup['working-directory'] == '${{ runner.temp }}' &&
  layer_setup['run'] == %q{printf 'MATHESIS_LAYER_CONTROL=%s/mathesis-publisher/template/docs/layer-mathesis/mathesis\n' "$RUNNER_TEMP" >> "$GITHUB_ENV"}
publisher_steps = publisher.fetch('steps')
readback_index = publisher_steps.index { |step| step['id'] == 'public_readback' }
raise 'public readback required before downstream App callers' unless readback_index
# Anonymous readback and independent curation can each outlive an earlier App
# token. Each downstream caller must mint its own narrow token at its boundary.
token_inputs = {
  'app-id' => '${{ vars.MATHESIS_APP_ID }}',
  'private-key' => '${{ secrets.MATHESIS_APP_PRIVATE_KEY }}',
  'owner' => 'mathesis-papers'
}
core_token_inputs = {
  'app-id' => '${{ vars.MATHESIS_CORE_APP_ID }}',
  'private-key' => '${{ secrets.MATHESIS_CORE_APP_PRIVATE_KEY }}',
  'owner' => 'the-omega-institute'
}
core_public_repositories = "mathesis-catalog\nmathesis-contribute\nmathesis-formalization\nmathesis-paper-template\n"
core_repositories = core_public_repositories + "mathesis-production-state\n"
core_state_mint = core_token_inputs.merge('repositories' => 'mathesis-production-state', 'permission-contents' => 'write')
core_material_mint = core_token_inputs.merge(
  'repositories' => "mathesis-catalog\nmathesis-production-state\n", 'permission-contents' => 'write'
)
core_publisher_mint = core_token_inputs.merge('repositories' => core_repositories, 'permission-contents' => 'write', 'permission-pull-requests' => 'read')
def core_env(id, profile, conditional = false)
  gate = "steps.#{id}.outputs.token"
  {
    'PUBLISHER_CORE_TOKEN' => "${{ steps.#{id}.outputs.token }}",
    'PUBLISHER_CORE_APP_ID' => conditional ? "${{ #{gate} && vars.MATHESIS_CORE_APP_ID || '' }}" : '${{ vars.MATHESIS_CORE_APP_ID }}',
    'PUBLISHER_CORE_APP_INSTALLATION_ID' => "${{ steps.#{id}.outputs.installation-id }}",
    'PUBLISHER_CORE_APP_PRIVATE_KEY' => conditional ? "${{ #{gate} && secrets.MATHESIS_CORE_APP_PRIVATE_KEY || '' }}" : '${{ secrets.MATHESIS_CORE_APP_PRIVATE_KEY }}',
    'PUBLISHER_CORE_PROFILE' => profile
  }
end
core_source_env = {
  'MATHESIS_CORE_SOURCE_TOKEN' => '${{ steps.core_source_app.outputs.token }}',
  'MATHESIS_CORE_SOURCE_APP_ID' => '${{ vars.MATHESIS_CORE_APP_ID }}',
  'MATHESIS_CORE_SOURCE_APP_INSTALLATION_ID' => '${{ steps.core_source_app.outputs.installation-id }}',
  'MATHESIS_CORE_SOURCE_APP_PRIVATE_KEY' => '${{ secrets.MATHESIS_CORE_APP_PRIVATE_KEY }}'
}
stage_core_source_env = core_source_env.merge(
  'MATHESIS_CORE_SOURCE_APP_ID' => "${{ !inputs.dry_run && vars.MATHESIS_CORE_APP_ID || '' }}",
  'MATHESIS_CORE_SOURCE_APP_PRIVATE_KEY' => "${{ !inputs.dry_run && secrets.MATHESIS_CORE_APP_PRIVATE_KEY || '' }}"
)
whole_core_source_env = {
  'MATHESIS_CORE_SOURCE_TOKEN' => "${{ steps.whole_core_app.outputs.token && steps.core_source_app.outputs.token || '' }}",
  'MATHESIS_CORE_SOURCE_APP_ID' => "${{ steps.whole_core_app.outputs.token && vars.MATHESIS_CORE_APP_ID || '' }}",
  'MATHESIS_CORE_SOURCE_APP_INSTALLATION_ID' => "${{ steps.whole_core_app.outputs.token && steps.core_source_app.outputs.installation-id || '' }}",
  'MATHESIS_CORE_SOURCE_APP_PRIVATE_KEY' => "${{ steps.whole_core_app.outputs.token && secrets.MATHESIS_CORE_APP_PRIVATE_KEY || '' }}"
}
# The live paper-source reader needs authenticated Metadata facts before stage,
# while dry-run/probe and the existing post-stage publication fences stay intact.
stage_index = publisher_steps.index { |step| step['id'] == 'stage' }
source_index = publisher_steps.index { |step| step['id'] == 'paper_source_app' }
core_source_index = publisher_steps.index { |step| step['id'] == 'core_source_app' }
test_index = publisher_steps.index { |step| step['name'] == 'Test native publisher, provider recovery and source curation' }
archive_mint_index = publisher_steps.index { |step| step['id'] == 'archive_core_app' }
archive_index = publisher_steps.index { |step| step['id'] == 'archives' }
preprint_archive_index = publisher_steps.index { |step| step['id'] == 'preprint_archives' }
preprint_archives = publisher_steps.fetch(preprint_archive_index)
archives = publisher_steps.fetch(archive_index)
archive_mint = publisher_steps.fetch(archive_mint_index)
raise 'accepted archives need their own state-only Core token after tests and before source mints' unless
  archive_mint_index == test_index + 1 && archive_index == archive_mint_index + 1 &&
  archive_mint['if'] == '${{ !inputs.dry_run }}' && !archive_mint['continue-on-error'] &&
  archive_mint['uses'] == 'actions/create-github-app-token@fee1f7d63c2ff003460e3d139729b119787bc349' &&
  archive_mint['with'] == core_state_mint
raise 'Zenodo authority must stay in the two native archive callers and be empty in dry runs' unless
  archives.dig('env', 'MATHESIS_ZENODO_ACCESS_TOKEN') == "${{ !inputs.dry_run && (secrets.MATHESIS_ZENODO_ACCESS_TOKEN || secrets.ZENODO_TOKEN) || '' }}" &&
  archives.dig('env', 'ARCHIVE_DRY_RUN') == "${{ inputs.dry_run && 'true' || 'false' }}" &&
  archives.dig('env', 'ARCHIVE_PRODUCTION_ENABLED') == "${{ vars.MATHESIS_ACCEPTED_ARCHIVES || 'disabled' }}" &&
  archives['run'].include?('[ "$ARCHIVE_PRODUCTION_ENABLED" = enabled ]') &&
  !archives.fetch('env').key?('PUBLISHER_TOKEN') &&
  archives['run'].include?('archive-publications reconcile') &&
  archives['run'].include?('mode+=(--apply)') &&
  publisher_steps.select { |step| step.fetch('env', {}).key?('MATHESIS_ZENODO_ACCESS_TOKEN') } == [archives, preprint_archives]
raise 'preprint archives require their independent activation and the existing state-only archive authority' unless
  preprint_archive_index == archive_index + 1 &&
  preprint_archives['if'] == "${{ vars.MATHESIS_PREPRINT_ARCHIVES == 'enabled' }}" &&
  preprint_archives.fetch('env') == archives.fetch('env').reject { |key, _| key == 'ARCHIVE_PRODUCTION_ENABLED' } &&
  preprint_archives['run'].include?('archive-preprints reconcile') &&
  preprint_archives['run'].include?('[ "$ARCHIVE_DRY_RUN" != true ]') &&
  preprint_archives['run'].include?('mode+=(--apply)')
raise 'source token must follow trusted tests and immediately precede stage' unless
  test_index && source_index && core_source_index && source_index == preprint_archive_index + 1 &&
  core_source_index == source_index + 1 && stage_index == core_source_index + 1
source_mint = publisher_steps.fetch(source_index)
raise 'source token must be read-only, default-revoked and absent in dry-run' unless
  source_mint['uses'] == 'actions/create-github-app-token@fee1f7d63c2ff003460e3d139729b119787bc349' &&
  source_mint['if'] == '${{ !inputs.dry_run }}' && !source_mint['continue-on-error'] &&
  source_mint['with'] == token_inputs.merge('permission-contents' => 'read')
core_source_mint = publisher_steps.fetch(core_source_index)
raise 'public core source mint must use only its independent read-only installation and four public repositories' unless
  core_source_mint['uses'] == source_mint['uses'] && core_source_mint['if'] == source_mint['if'] &&
  !core_source_mint['continue-on-error'] &&
  core_source_mint['with'] == core_token_inputs.merge('repositories' => core_public_repositories, 'permission-contents' => 'read')
source_env = {
  'MATHESIS_PAPER_SOURCE_TOKEN' => '${{ steps.paper_source_app.outputs.token }}',
  'MATHESIS_PAPER_SOURCE_APP_ID' => '${{ vars.MATHESIS_APP_ID }}',
  'MATHESIS_PAPER_SOURCE_APP_INSTALLATION_ID' => '${{ steps.paper_source_app.outputs.installation-id }}',
  'MATHESIS_PAPER_SOURCE_APP_PRIVATE_KEY' => '${{ secrets.MATHESIS_APP_PRIVATE_KEY }}'
}
stage_source_env = source_env.merge(
  'MATHESIS_PAPER_SOURCE_APP_ID' => "${{ !inputs.dry_run && vars.MATHESIS_APP_ID || '' }}",
  'MATHESIS_PAPER_SOURCE_APP_PRIVATE_KEY' => "${{ !inputs.dry_run && secrets.MATHESIS_APP_PRIVATE_KEY || '' }}"
)
raise 'source credentials must stay in native source-reading callers and be absent in dry-run' unless
  publisher_steps.fetch(stage_index).fetch('env') == stage_source_env.merge(stage_core_source_env) &&
  publisher_steps.select { |step| step.fetch('env', {}).keys.any? { |key| key.start_with?('MATHESIS_PAPER_SOURCE_') } }.map { |step| step['id'] } == %w[stage projection lean4human_delivery whole_reconcile materials material_publish]
%w[app app_no_issues].each do |id|
  index = publisher_steps.index { |step| step['id'] == id }
  raise 'write token must remain after successful stage and absent in dry-run' unless index && index > stage_index &&
    publisher_steps[index]['if'].include?('!inputs.dry_run') && !publisher_steps[index]['if'].include?('always()')
end
raise 'Issues authority must be opt-in, with the existing no-Issues path as default and fallback' unless
  publisher_steps.find { |step| step['id'] == 'app' }['if'] ==
    "${{ !inputs.dry_run && vars.MATHESIS_PUBLISHER_ISSUES == 'enabled' }}" &&
  publisher_steps.find { |step| step['id'] == 'app_no_issues' }['if'] ==
    "${{ !inputs.dry_run && (vars.MATHESIS_PUBLISHER_ISSUES != 'enabled' || steps.app.outcome == 'failure') }}"
projection = publisher_steps.find { |step| step['id'] == 'projection' }
core_mint_index = publisher_steps.index { |step| step['id'] == 'core_app' }
core_mint = publisher_steps.fetch(core_mint_index)
raise 'projection core mint must follow stage and immediately precede apply with five repositories and no PR-write scope' unless
  core_mint_index > stage_index && publisher_steps.fetch(core_mint_index + 1) == projection &&
  core_mint['if'] == '${{ !inputs.dry_run }}' && !core_mint['continue-on-error'] &&
  core_mint['uses'] == source_mint['uses'] && core_mint['with'] == core_publisher_mint
renewal_env = {
  'PUBLISHER_APP_ID' => '${{ vars.MATHESIS_APP_ID }}',
  'PUBLISHER_APP_INSTALLATION_ID' => '${{ steps.app.outputs.installation-id || steps.app_no_issues.outputs.installation-id }}',
  'PUBLISHER_APP_PRIVATE_KEY' => '${{ secrets.MATHESIS_APP_PRIVATE_KEY }}'
}
raise 'projection must pass the existing App identity only to its Rust renewing client' unless
  projection['run'] == 'scripts/catalog-control publish apply --stage "$RUNNER_TEMP/mathesis-publisher"' &&
  projection.fetch('env') == renewal_env.merge(source_env).merge(core_source_env).merge(core_env('core_app', 'publisher')).merge(
    'PUBLISHER_TOKEN' => '${{ steps.app.outputs.token || steps.app_no_issues.outputs.token }}',
    'PUBLISHER_ISSUES' => "${{ steps.app.outcome == 'success' && '1' || '0' }}"
  ) && publisher_steps.select { |step| step.fetch('env', {}).keys.any? { |key| key.start_with?('PUBLISHER_APP_') } } == [projection]
write_permissions = {'permission-administration' => 'write', 'permission-contents' => 'write',
                     'permission-pull-requests' => 'write', 'permission-pages' => 'write', 'permission-workflows' => 'write'}
%w[app app_no_issues].each do |id|
  expected = token_inputs.merge(write_permissions)
  expected['permission-issues'] = 'write' if id == 'app'
  raise 'projection renewal must preserve the existing App permission selection' unless
    publisher_steps.find { |step| step['id'] == id }.fetch('with') == expected
end
raise 'probe job must remain token-free' if workflow['jobs']['material-access']['steps'].any? { |step|
  step.fetch('uses', '').include?('create-github-app-token') ||
    step.fetch('env', {}).keys.any? { |key| key.start_with?('MATHESIS_PAPER_SOURCE_', 'MATHESIS_CORE_SOURCE_', 'PUBLISHER_') }
}
whole_index = publisher_steps.index { |step| step['id'] == 'whole_app' }
whole_mint = publisher_steps.fetch(whole_index)
whole_core_mint = publisher_steps.fetch(whole_index + 1)
whole = publisher_steps.fetch(whole_index + 2)
whole_gate = "${{ !cancelled() && steps.stage.outcome == 'success' && !inputs.material_key && !inputs.dry_run && vars.MATHESIS_WHOLE_PAPER_AUTOMATION == 'enabled' }}"
raise 'whole caller must follow ordinary publication and use a fresh scoped token' unless
  whole_index > readback_index && whole['id'] == 'whole_reconcile' &&
  whole_mint['if'] == whole_gate && whole_mint['uses'] == 'actions/create-github-app-token@fee1f7d63c2ff003460e3d139729b119787bc349' &&
  whole_mint['with'] == token_inputs.merge('permission-contents' => 'write', 'permission-pull-requests' => 'write') &&
  !whole_mint['continue-on-error'] && whole['if'] == "${{ !cancelled() && steps.stage.outcome == 'success' && !inputs.material_key }}" &&
  whole_core_mint['id'] == 'whole_core_app' && whole_core_mint['if'] == whole_gate &&
  whole_core_mint['uses'] == source_mint['uses'] && !whole_core_mint['continue-on-error'] &&
  whole_core_mint['with'] == core_state_mint
whole_env = whole.fetch('env')
raise 'whole dry-run must have no provider/write/source secret capability' unless
  whole_env['PUBLISHER_TOKEN'] == '${{ steps.whole_app.outputs.token }}' &&
  whole_env['WHOLE_EFFECTS'] == "${{ !inputs.dry_run && vars.MATHESIS_WHOLE_PAPER_AUTOMATION == 'enabled' }}" &&
  whole_env['MATHESIS_PAPER_SOURCE_APP_ID'] == "${{ steps.whole_app.outputs.token && vars.MATHESIS_APP_ID || '' }}" &&
  whole_env['MATHESIS_PAPER_SOURCE_APP_INSTALLATION_ID'] == '${{ steps.whole_app.outputs.installation-id }}' &&
  whole_env['MATHESIS_PAPER_SOURCE_APP_PRIVATE_KEY'] == "${{ steps.whole_app.outputs.token && secrets.MATHESIS_APP_PRIVATE_KEY || '' }}" &&
  whole_env['CMA_TOKEN'] == "${{ steps.whole_app.outputs.token && secrets.MATHESIS_MATERIALS_CMA_TOKEN || '' }}" &&
  core_env('whole_core_app', 'state', true).merge(whole_core_source_env).all? { |key, value| whole_env[key] == value } &&
  whole['run'].include?('scripts/catalog-control paper-pipeline reconcile --source-first') &&
  whole['run'].include?('if [ "$WHOLE_EFFECTS" = true ]; then') && whole['run'].include?('mode+=(--apply)')
production = JSON.parse(File.read('production.json'))
material_build = publisher_steps.find { |step| step['id'] == 'material_build' }.fetch('run')
raise 'native runtime must be prepared before the pinned renderer, with no container bootstrap' unless
  material_build.index('hosted-materials prepare-runtime') < material_build.index('docker run') &&
  material_build.include?('--env MATHESIS_LAYER_BIN --env MATHESIS_LAYER_NO_BUILD=1') &&
  material_build.include?('--env MATERIAL_TOOLCHAIN_IMAGE="$material_image"') &&
  material_build.include?('--mount "type=bind,src=$MATHESIS_LAYER_BIN,dst=$MATHESIS_LAYER_BIN,readonly"')
renderer = material_build[material_build.index('docker run')..-1]
raise 'renderer must not inherit App, source-reader or provider credentials' if
  renderer.match?(/--env-file|(?:--env(?:\s+|=)|-e\s*)(?:PUBLISHER|MATHESIS_(?:CORE|PAPER)_SOURCE|CMA_TOKEN|GH_TOKEN)/)
whole_policy = production.fetch('whole_paper')
new_admissions = whole_policy.fetch('new_admissions')
raise 'whole-paper policy requires a boolean admission flag, enabled recovery and prepared publication, and the CMA backend' unless
  [true, false].include?(new_admissions) &&
  whole_policy.slice('enabled', 'new_admissions', 'prepared_publication', 'backend') ==
    {'enabled' => true, 'new_admissions' => new_admissions, 'prepared_publication' => true, 'backend' => 'cma'} &&
  (whole_policy.keys - %w[enabled new_admissions prepared_publication backend lane source_concurrency template_projection prepared_feed_max_bytes]).empty? &&
  [nil, 'collection', 'external'].include?(whole_policy['lane']) &&
  (whole_policy['source_concurrency'].nil? || (1..32).cover?(whole_policy['source_concurrency'])) &&
  [nil, true, false].include?(whole_policy['template_projection']) &&
  (whole_policy['prepared_feed_max_bytes'].nil? ||
    (whole_policy['prepared_feed_max_bytes'].is_a?(Integer) && (1..(32 * 1024 * 1024)).cover?(whole_policy['prepared_feed_max_bytes'])))
delivery_mint_index = publisher_steps.index { |step| step['id'] == 'lean4human_app' }
delivery = publisher_steps.fetch(delivery_mint_index + 1)
delivery_mint = publisher_steps.fetch(delivery_mint_index)
raise 'Lean4Human delivery requires fresh state-only authority and opt-in' unless
  delivery_mint_index > readback_index && delivery['id'] == 'lean4human_delivery' &&
  delivery_mint['if'] == delivery['if'] && delivery['if'].include?('!inputs.dry_run') &&
  delivery['if'].include?("steps.projection.outcome == 'success'") &&
  delivery['if'].include?("steps.public_readback.outcome == 'success'") &&
  delivery['if'].include?("vars.MATHESIS_LEAN4HUMAN_AUTOMATION == 'enabled'") &&
  delivery_mint['uses'] == 'actions/create-github-app-token@fee1f7d63c2ff003460e3d139729b119787bc349' &&
  delivery_mint['with'] == core_state_mint &&
  !delivery.fetch('env').key?('PUBLISHER_TOKEN') &&
  source_env.merge(core_source_env).merge(core_env('lean4human_app', 'state')).all? { |key, value| delivery.fetch('env')[key] == value }
curation_checkout = publisher_steps.find { |step| step['name'] == 'Read protected contribution sources' }
curation_mint = publisher_steps.find { |step| step['id'] == 'curation_app' }
curation = publisher_steps.find { |step| step['name'] == 'Prepare the whole canonical queue and resume target operations' }
# Upstream curation is enabled with the material opt-in, a fresh two-repository
# contents-only Core token and a read-only contribution checkout. Downstream
# maintenance PRs (--maintenance) are never requested by the production caller.
core_curation_mint = core_token_inputs.merge(
  'repositories' => "mathesis-formalization\nmathesis-production-state\n", 'permission-contents' => 'write'
)
curation_gate = "${{ !cancelled() && !inputs.dry_run && vars.MATHESIS_MATERIALS_AUTOMATION == 'enabled' }}"
raise 'upstream curation must run without downstream PR authority and never borrow paper authority' unless
  [curation_checkout, curation_mint, curation].all? { |step| step['if'] == curation_gate } &&
  publisher_steps.index(curation_mint) > readback_index &&
  curation_checkout.dig('with', 'repository') == 'the-omega-institute/mathesis-contribute' &&
  curation_checkout.dig('with', 'ref') == 'main' &&
  curation_checkout.dig('with', 'persist-credentials') == false &&
  curation_mint['uses'] == source_mint['uses'] && curation_mint['with'] == core_curation_mint &&
  curation['run'].include?('scripts/catalog-control curate-targets --contribute') &&
  !curation['run'].include?('--maintenance') &&
  !curation.fetch('env').key?('PUBLISHER_TOKEN') &&
  core_env('curation_app', 'curation').all? { |key, value| curation.fetch('env')[key] == value }
reconcile_index = publisher_steps.index { |step| step['id'] == 'reconcile_app' }
reconcile_mint = publisher_steps.fetch(reconcile_index)
reconcile_core_mint = publisher_steps.fetch(reconcile_index + 1)
materials = publisher_steps.fetch(reconcile_index + 2)
raise 'material reconciliation must freshly mint independent paper and two-repository Core capabilities' unless
  reconcile_index > readback_index && materials['id'] == 'materials' &&
  reconcile_core_mint['id'] == 'reconcile_core_app' &&
  [reconcile_mint, reconcile_core_mint].all? { |step|
    step['if'] == materials['if'] && step['if'].include?('!inputs.dry_run') &&
      step['if'].include?("vars.MATHESIS_MATERIALS_AUTOMATION == 'enabled'") &&
      step['uses'] == source_mint['uses'] && !step['continue-on-error']
  } && reconcile_mint['with'] == token_inputs.merge('permission-contents' => 'write') &&
  reconcile_core_mint['with'] == core_material_mint &&
  materials.dig('env', 'PUBLISHER_TOKEN') == '${{ steps.reconcile_app.outputs.token }}'
raise 'manual selection must reach only the existing saved material recovery through quoted argv' unless
  materials.dig('env', 'MATERIAL_RECOVERY_KEY') == "${{ inputs.material_key || '' }}" &&
  materials['run'].include?('if [ "$PROJECTION_OUTCOME" != success ] || [ -n "$MATERIAL_RECOVERY_KEY" ]; then') &&
  materials['run'].include?('mode+=(--resume-only)') &&
  materials['run'].include?('mode+=(--key "$MATERIAL_RECOVERY_KEY")') &&
  materials['run'].include?('scripts/catalog-control hosted-materials reconcile') &&
  materials['run'].include?('"${mode[@]}"') &&
  !materials['run'].include?('${{')
# Execute the real argument preamble: normal schedule/manual behavior is
# unchanged, and even hostile input remains one literal argument for Rust.
material_preamble = materials['run'].split('scripts/catalog-control hosted-materials reconcile', 2).first
key = 'a' * 64
[['success', '', []], ['failure', '', ['--resume-only']],
 ['success', key, ['--resume-only', '--key', key]],
 ['failure', key, ['--resume-only', '--key', key]],
 ['success', '$(exit 7) with spaces', ['--resume-only', '--key', '$(exit 7) with spaces']]].each do |outcome, selected, expected|
  script = material_preamble + "\nfor argument in \"${mode[@]}\"; do printf '%s\\0' \"$argument\"; done\n"
  output, status = Open3.capture2e({'PROJECTION_OUTCOME' => outcome, 'MATERIAL_RECOVERY_KEY' => selected}, 'bash', '-c', script)
  raise 'selected material recovery changed default arguments or evaluated input' unless
    status.success? && output.split("\0") == expected
end
material_app_index = publisher_steps.index { |step| step['id'] == 'material_app' }
material_mint = publisher_steps.fetch(material_app_index)
material_core_mint = publisher_steps.fetch(material_app_index + 1)
material_publish = publisher_steps.fetch(material_app_index + 2)
material_attention = publisher_steps.fetch(material_app_index + 3)
[materials, material_publish].each do |caller|
  actual = caller.fetch('env').select { |key, _| key.start_with?('MATHESIS_PAPER_SOURCE_') }
  raise 'material source reads require the original read-only token and complete renewable identity' unless actual == source_env
end
raise 'post-render material publication requires fresh separate paper and two-repository Core capabilities' unless
  material_core_mint['id'] == 'material_core_app' && material_publish['id'] == 'material_publish' &&
  material_mint['if'] == "${{ !cancelled() && steps.materials.outputs.ready == 'true' }}" &&
  material_core_mint['if'] == material_mint['if'] &&
  [material_mint, material_core_mint].all? { |step| step['uses'] == source_mint['uses'] && !step['continue-on-error'] } &&
  material_mint['with'] == token_inputs.merge('permission-contents' => 'write', 'permission-workflows' => 'write') &&
  material_core_mint['with'] == core_material_mint &&
  material_attention['name'] == 'Preserve a build or publication failure without restarting authoring' &&
  [material_publish, material_attention].all? { |step| step.dig('env', 'PUBLISHER_TOKEN') == '${{ steps.material_app.outputs.token }}' }
raise 'only explicit selected publication may request the bounded native readback wait' unless
  material_publish.dig('env', 'MATERIAL_RECOVERY_KEY') == "${{ inputs.material_key || '' }}" &&
  material_publish['run'].include?('if [ -n "$MATERIAL_RECOVERY_KEY" ]; then') &&
  material_publish['run'].include?('mode+=(--wait-for-readback)') &&
  material_publish['run'].include?('scripts/catalog-control hosted-materials publish') &&
  material_publish['run'].include?('"${mode[@]}"') && !material_publish['run'].include?('${{')
publish_preamble = material_publish['run'].split('scripts/catalog-control hosted-materials publish', 2).first
[['', []], [key, ['--wait-for-readback']], ['$(exit 7) with spaces', ['--wait-for-readback']]].each do |selected, expected|
  script = publish_preamble + "\nfor argument in \"${mode[@]}\"; do printf '%s\\0' \"$argument\"; done\n"
  output, status = Open3.capture2e({'MATERIAL_RECOVERY_KEY' => selected}, 'bash', '-c', script)
  raise 'selected publication changed default argv or evaluated the key' unless status.success? && output.split("\0") == expected
end
attention_gate = "${{ !cancelled() && steps.materials.outputs.ready == 'true' && (steps.material_build.outcome == 'failure' || (steps.material_publish.outcome == 'failure' && steps.material_publish.outputs.source_committed != 'true')) }}"
raise 'acknowledged source publication must retain its original pending readback instead of host-build attention' unless material_attention['if'] == attention_gate
# The exact expression above is pinned before these route examples; source_committed
# is emitted by Rust only after the checked source publication acknowledges its SHA.
[['success', 'success', '', false], ['failure', 'skipped', '', true],
 ['success', 'failure', '', true], ['success', 'failure', 'true', false],
 ['failure', 'failure', 'true', true]].each do |build, publication, committed, expected|
  actual = build == 'failure' || (publication == 'failure' && committed != 'true')
  raise 'build/pre-commit failures or committed readback waits changed attention routing' unless actual == expected
end
core_callers = {
  archives => core_env('archive_core_app', 'state', true),
  preprint_archives => core_env('archive_core_app', 'state', true),
  projection => core_env('core_app', 'publisher'),
  delivery => core_env('lean4human_app', 'state'),
  whole => core_env('whole_core_app', 'state', true),
  curation => core_env('curation_app', 'curation'),
  materials => core_env('reconcile_core_app', 'material'),
  material_publish => core_env('material_core_app', 'material'),
  material_attention => core_env('material_core_app', 'state').reject { |name, _| name == 'PUBLISHER_CORE_TOKEN' }
}
core_callers.each do |caller, expected|
  actual = caller.fetch('env').select { |key, _| key.start_with?('PUBLISHER_CORE_') }
  raise 'Core write credentials must retain their own exact mint, profile, renewal identity and no fallback' unless actual == expected
end
raise 'Core write credentials escaped their scoped native callers' unless
  publisher_steps.select { |step| step.fetch('env', {}).keys.any? { |key| key.start_with?('PUBLISHER_CORE_') } } == core_callers.keys
core_source_callers = {
  publisher_steps.fetch(stage_index) => stage_core_source_env,
  projection => core_source_env,
  delivery => core_source_env,
  whole => whole_core_source_env,
  materials => core_source_env,
  publisher_steps.find { |step| step['id'] == 'material_build' } => core_source_env,
  material_publish => core_source_env,
  material_attention => core_source_env
}
core_source_callers.each do |caller, expected|
  actual = caller.fetch('env').select { |key, _| key.start_with?('MATHESIS_CORE_SOURCE_') }
  raise 'Core source credentials must remain read-only, independent and empty in dry-run' unless actual == expected
end
raise 'Core source credentials escaped their native host callers' unless
  publisher_steps.select { |step| step.fetch('env', {}).keys.any? { |key| key.start_with?('MATHESIS_CORE_SOURCE_') } } == core_source_callers.keys
raise 'an unreviewed installation mint was added to the production caller' unless
  publisher_steps.select { |step| step.fetch('uses', '').include?('create-github-app-token') }.map { |step| step['id'] } ==
    %w[archive_core_app paper_source_app core_source_app app app_no_issues core_app lean4human_app whole_app whole_core_app curation_app reconcile_app reconcile_core_app material_app material_core_app]
publisher_steps.drop(readback_index + 1).each do |step|
  token = step.fetch('env', {}).fetch('PUBLISHER_TOKEN', '')
  raise 'upfront App token reused after public readback' if token.match?(/steps\.app(?:_no_issues)?\./)
  core_token = step.fetch('env', {}).fetch('PUBLISHER_CORE_TOKEN', '')
  raise 'upfront Core publisher token reused after public readback' if core_token.match?(/steps\.core_app\./)
end
receipt_upload=publisher_steps.find { |step|step['name']=='Keep the checked inventory and publication receipts' }
archive_receipts=%w[mathesis-accepted-archives.json mathesis-accepted-archives.summary.json mathesis-publisher/archive-publications-original.json mathesis-publisher/archive-publications-original-summary.json mathesis-publisher/archive-publications.json mathesis-publisher/archive-publications-summary.json]
archive_receipts += %w[mathesis-preprint-archives.json mathesis-preprint-archives.summary.json mathesis-publisher/archive-preprints.json]
raise 'original and revalidated archive outcomes must survive failure in the existing receipt artifact' unless
  receipt_upload['if']=='always()' && archive_receipts.all? { |path|receipt_upload.dig('with','path').lines.map(&:strip).include?("${{ runner.temp }}/#{path}") }
check_job = workflow.fetch('jobs').fetch('prepared-lean-check')
check_steps = check_job.fetch('steps')
check_mints = check_steps.select { |step| step.fetch('uses', '').include?('create-github-app-token') }
check_caller = check_steps.last
raise 'prepared Lean check must follow publication, stay opt-in and use one state-only token' unless
  check_job['needs'] == 'publish' &&
  check_job['if'] == "${{ !cancelled() && !inputs.probe_only && !inputs.dry_run && !inputs.material_key && vars.MATHESIS_PREPARED_LEAN_CHECK != 'disabled' && github.ref == format('refs/heads/{0}', github.event.repository.default_branch) }}" &&
  check_mints.map { |step| step['id'] } == ['check_core_app'] && check_mints.first['with'] == core_state_mint &&
  check_steps.select { |step| step['uses'].to_s.start_with?('actions/checkout') }.all? { |step| step.dig('with', 'persist-credentials') == false } &&
  check_caller.fetch('env') == core_env('check_core_app', 'state') &&
  check_caller['run'].include?('scripts/catalog-control paper-pipeline check-prepared --workspace "$RUNNER_TEMP/lean-workspace"') &&
  check_steps.none? { |step| step.fetch('env', {}).keys.any? { |key| key.start_with?('CMA_', 'PUBLISHER_TOKEN', 'MATHESIS_PAPER_SOURCE_') } }
engineering = YAML.load_file('.github/workflows/paper-engineering.yml')
engineering_triggers = engineering['on'] || engineering[true]
raise 'engineering must be explicitly selected and serialized' unless
  engineering_triggers.keys == ['workflow_dispatch'] &&
  engineering_triggers.dig('workflow_dispatch', 'inputs', 'action', 'options') == %w[prepare propose complete status] &&
  engineering['permissions'] == {'contents' => 'read'} &&
  engineering['concurrency'] == {'group'=>'mathesis-paper-engineering-${{ inputs.repository_id }}', 'cancel-in-progress'=>false}
engineering_job = engineering.fetch('jobs').fetch('engineering')
raise 'engineering must run on the catalog default branch' unless
  engineering_job['if'] == "github.ref == format('refs/heads/{0}', github.event.repository.default_branch)"
engineering_steps = engineering_job.fetch('steps')
engineering_mints = engineering_steps.select { |step| step.fetch('uses', '').include?('create-github-app-token') }
raise 'engineering requires selected owner and state-only installation mints' unless
  engineering_mints.map { |step| step['id'] } == %w[paper_app state_app] &&
  engineering_mints.first['with'] == token_inputs.merge('repositories'=>'${{ steps.pin.outputs.paper }}',
    'permission-administration'=>'write', 'permission-actions'=>'read', 'permission-contents'=>'write',
    'permission-pull-requests'=>'write', 'permission-workflows'=>'write') &&
  engineering_mints.last['with'] == core_state_mint
engineering_caller = engineering_steps.last
raise 'engineering must scope the native command to one work, repository and edition' unless
  engineering_caller['run'].include?('scripts/catalog-control paper-engineering "$ACTION" --work "$WORK"') &&
  engineering_caller['run'].include?('--repository-id "$REPOSITORY_ID" --version "$VERSION" --apply') &&
  engineering_steps.none? { |step| step.fetch('env', {}).keys.any? { |key| key.start_with?('CMA_') } }
sync = YAML.load_file('.github/workflows/lean4human-sync.yml')
sync_triggers = sync['on'] || sync[true]
raise 'Lean4Human sync must default to a secret-free manual plan with hourly compensation' unless
  sync_triggers.dig('workflow_dispatch', 'inputs', 'apply', 'default') == false &&
  sync_triggers.dig('workflow_dispatch', 'inputs', 'mode') == {
    'description' => 'Observe original IDs without receiver writes, or reconcile deliveries',
    'type' => 'choice', 'options' => %w[observe reconcile], 'default' => 'observe'
  } &&
  sync_triggers.dig('workflow_dispatch', 'inputs', 'identity') == {
    'description' => 'Optional original Mathesis target identity (observe mode only)',
    'type' => 'string', 'default' => ''
  } &&
  sync_triggers.dig('workflow_dispatch', 'inputs', 'read_results') == {
    'description' => 'Read public results for original deliveries and checkpoint the private ledger (no sends)',
    'type' => 'boolean', 'default' => false
  } &&
  sync_triggers.dig('workflow_dispatch', 'inputs', 'result_limit') == {
    'description' => 'Maximum original ready publications to read (1..100)', 'type' => 'string', 'default' => '10'
  } &&
  sync_triggers['schedule'] == [{'cron' => '47 * * * *'}] &&
  sync_triggers.dig('workflow_run', 'workflows') == ['Publish Mathesis papers'] &&
  sync_triggers.dig('workflow_run', 'types') == ['completed'] &&
  sync_triggers.keys.sort == %w[schedule workflow_dispatch workflow_run] &&
  sync['permissions'] == {'contents' => 'read'} &&
  sync['concurrency'] == {'group' => 'mathesis-lean4human-publication-sync', 'cancel-in-progress' => false}
sync_job = sync.fetch('jobs').fetch('sync')
sync_steps = sync_job.fetch('steps')
native = sync_steps.find { |s| s['id'] == 'native' }
result_mint = sync_steps.find { |s| s['id'] == 'result_state' }
result_reader = sync_steps.find { |s| s['id'] == 'results' }
sync_plan = sync_steps.find { |s| s['id'] == 'plan' }
sync_mint = sync_steps.find { |s| s['id'] == 'state' }
sync_sender = sync_steps.find { |s| s['id'] == 'reconcile' }
raise 'sync must check default-branch native controls before separate serialized state-only mints' unless
  sync['jobs'].keys == ['sync'] && sync_job['runs-on'] == 'ubuntu-24.04' && sync_job['timeout-minutes'] == 45 &&
  sync_job.fetch('env') == {'MATHESIS_CATALOG_CONTROL_BINARY' => '${{ github.workspace }}/target/debug/mathesis-catalog-control'} &&
  sync_steps.map { |s| s['id'] } == [nil, 'native', 'result_state', 'results', 'plan', 'state', 'reconcile', nil] &&
  sync_steps.none? { |s| s['continue-on-error'] } &&
  [result_mint, result_reader, sync_plan, sync_mint, sync_sender].all? { |s| s.fetch('if').include?('!cancelled()') } &&
  native['run'] == "cargo fmt --all --check\ncargo test --locked --lib lean4human_sync::\ncargo build --locked\n" &&
  [native, sync_plan].all? { |s| !s.key?('env') } &&
  sync_steps.first['with'] == {'ref' => '${{ github.event.repository.default_branch }}', 'persist-credentials' => false} &&
  [result_mint, sync_mint].all? { |s| s['uses'] == source_mint['uses'] && s['with'] == core_state_mint } &&
  sync_steps.select { |s| s['uses'].to_s.include?('create-github-app-token') } == [result_mint, sync_mint]
expected_sync_run = <<~'BASH'
  if [ "$SYNC_MODE" = observe ]; then
    args=(lean4human-sync observe --apply --limit "$SYNC_LIMIT")
    if [ -n "$SYNC_IDENTITY" ]; then
      args+=(--identity "$SYNC_IDENTITY")
    fi
    scripts/catalog-control "${args[@]}" --report "$RUNNER_TEMP/lean4human-sync.json"
  elif [ "$SYNC_MODE" = reconcile ] && [ -z "$SYNC_IDENTITY" ]; then
    scripts/catalog-control lean4human-sync reconcile --apply \
      --limit "$SYNC_LIMIT" --max-in-flight "$SYNC_MAX_IN_FLIGHT" \
      --report "$RUNNER_TEMP/lean4human-sync.json"
  else
    echo 'Unsupported sync mode or identity supplied outside observe mode' >&2
    exit 2
  fi
BASH
raise 'result collection requires only original subject and state capability, with one bounded native read and no source discovery' unless
  result_reader.fetch('env') == core_env('result_state', 'state').merge(
    'MATHESIS_LEAN4HUMAN_SYNC_SUBJECT' => '${{ vars.MATHESIS_LEAN4HUMAN_SYNC_SUBJECT }}',
    'RESULT_LIMIT' => "${{ inputs.result_limit || vars.MATHESIS_LEAN4HUMAN_RESULTS_LIMIT || '10' }}"
  ) &&
  result_reader['run'] == "scripts/catalog-control lean4human-sync read-results --apply \\\n  --limit \"$RESULT_LIMIT\" --report \"$RUNNER_TEMP/lean4human-results.json\"\n" &&
  sync_plan['run'] == 'scripts/catalog-control lean4human-sync plan --report "$RUNNER_TEMP/lean4human-plan.json"' &&
  sync_sender.fetch('env') == core_env('state', 'state').merge(
    'MATHESIS_LEAN4HUMAN_AUTOMATION' => '${{ vars.MATHESIS_LEAN4HUMAN_AUTOMATION }}',
    'MATHESIS_LEAN4HUMAN_SYNC_SUBJECT' => '${{ vars.MATHESIS_LEAN4HUMAN_SYNC_SUBJECT }}',
    'MATHESIS_LEAN4HUMAN_SYNC_AUTH' => "${{ vars.MATHESIS_LEAN4HUMAN_SYNC_AUTH || 'service-account' }}",
    'MATHESIS_LEAN4HUMAN_SYNC_SERVICE_SLUG' => '${{ vars.MATHESIS_LEAN4HUMAN_SYNC_SERVICE_SLUG }}',
    'MATHESIS_LEAN4HUMAN_SYNC_CONNECTION_ID' => '${{ vars.MATHESIS_LEAN4HUMAN_SYNC_CONNECTION_ID }}',
    'MATHESIS_LEAN4HUMAN_SYNC_NYXID_KEY' => '${{ secrets.MATHESIS_LEAN4HUMAN_SYNC_NYXID_KEY }}',
    'MATHESIS_LEAN4HUMAN_AGENT_DISCLOSURE' => '${{ vars.MATHESIS_LEAN4HUMAN_AGENT_DISCLOSURE }}',
    'MATHESIS_LEAN4HUMAN_SYNC_CLIENT_ID' => '${{ vars.MATHESIS_LEAN4HUMAN_SYNC_CLIENT_ID }}',
    'MATHESIS_LEAN4HUMAN_SYNC_CLIENT_SECRET' => '${{ secrets.MATHESIS_LEAN4HUMAN_SYNC_CLIENT_SECRET }}',
    'SYNC_LIMIT' => "${{ inputs.limit || vars.MATHESIS_LEAN4HUMAN_SYNC_LIMIT || '1' }}",
    'SYNC_MAX_IN_FLIGHT' => "${{ inputs.max_in_flight || vars.MATHESIS_LEAN4HUMAN_SYNC_MAX_IN_FLIGHT || '10' }}",
    'SYNC_MODE' => "${{ inputs.mode || (vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION == 'enabled' && 'reconcile' || 'observe') }}",
    'SYNC_IDENTITY' => '${{ inputs.identity }}'
  ) &&
  sync_sender['run'] == expected_sync_run &&
  sync_steps.last['if'] == 'always()' &&
  sync_steps.last.dig('with', 'path').lines.map(&:strip) == %w[lean4human-plan.json lean4human-sync.json lean4human-results.json].map { |name| "${{ runner.temp }}/#{name}" }

# Exercise the actual workflow expressions, including Actions' explicit status
# guards after failed steps. Only this small boolean/string expression grammar
# is accepted; no workflow text can execute arbitrary Ruby.
def sync_condition(expression, context)
  expression = expression.delete_prefix('${{').delete_suffix('}}').strip
  expression = expression.gsub("format('refs/heads/{0}', github.event.repository.default_branch)") {
    "refs/heads/#{context.fetch('github.event.repository.default_branch')}".dump
  }.gsub('!cancelled()', (!context.fetch('cancelled')).to_s)
  expression = expression.gsub(/\b(?:github|vars|inputs|steps)\.[a-zA-Z0-9_.-]+/) { |key| context.fetch(key).inspect }
  literal = /'[^']*'|"(?:\\.|[^"\\])*"/
  expression = expression.gsub(/(#{literal})\s*(==|!=)\s*(#{literal})/) do
    decode = ->(token) { token.start_with?("'") ? token[1...-1] : JSON.parse(token) }
    equal = decode.call(Regexp.last_match(1)) == decode.call(Regexp.last_match(3))
    (Regexp.last_match(2) == '==' ? equal : !equal).to_s
  end
  # Evaluate only booleans/operators after decoding string comparisons as data.
  # Quotes, interpolation and identifiers cannot enter the evaluator.
  tokens = expression.scan(/\s+|&&|\|\||==|!=|[!()]|\btrue\b|\bfalse\b/)
  raise "unsupported sync expression: #{expression}" unless tokens.join == expression
  !!eval(expression, binding, __FILE__, __LINE__)
end
sync_context = {
  'github.repository' => 'the-omega-institute/mathesis-catalog', 'github.ref' => 'refs/heads/main',
  'github.event.repository.default_branch' => 'main', 'github.event_name' => 'workflow_dispatch',
  'github.event.workflow_run.conclusion' => 'success',
  'github.event.workflow_run.head_repository.full_name' => 'the-omega-institute/mathesis-catalog',
  'github.event.workflow_run.head_branch' => 'main', 'github.event.workflow_run.event' => 'schedule',
  'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION' => '', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION' => '',
  'inputs.apply' => false, 'inputs.read_results' => false, 'cancelled' => false,
  'steps.native.outcome' => 'success', 'steps.result_state.outcome' => 'success',
  'steps.results.outcome' => 'success', 'steps.plan.outcome' => 'success', 'steps.state.outcome' => 'success'
}
# Expected: job, result mint/read, discovery plan, sender mint/reconcile.
sync_cases = [
  ['manual default', {}, [true, false, true, false]],
  ['manual plan ignores automation flags', {'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'enabled', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled'}, [true, false, true, false]],
  ['manual read only', {'inputs.read_results'=>true}, [true, true, false, false]],
  ['manual sender only', {'inputs.apply'=>true}, [true, false, true, true]],
  ['manual both', {'inputs.apply'=>true, 'inputs.read_results'=>true}, [true, true, true, true]],
  ['automatic default off', {'github.event_name'=>'schedule'}, [false, false, false, false]],
  ['automatic result only', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled'}, [true, true, false, false]],
  ['automatic paused delivery observation', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe'}, [true, false, true, true]],
  ['automatic paused observation and results', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled'}, [true, true, true, true]],
  ['unknown automation stays off', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'unknown', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'unknown'}, [false, false, false, false]],
  ['unknown sender does not suppress collector', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'unknown', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled'}, [true, true, false, false]],
  ['automatic sender only', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'enabled'}, [true, false, true, true]],
  ['automatic both', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'enabled', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled'}, [true, true, true, true]],
  ['unavailable current discovery still collects', {'inputs.apply'=>true, 'inputs.read_results'=>true, 'steps.plan.outcome'=>'failure'}, [true, true, true, false]],
  ['failed result read still permits sender', {'inputs.apply'=>true, 'inputs.read_results'=>true, 'steps.results.outcome'=>'failure'}, [true, true, true, true]],
  ['sender failure retains earlier collection', {'inputs.apply'=>true, 'inputs.read_results'=>true, 'steps.reconcile.outcome'=>'failure'}, [true, true, true, true]],
  ['paused discovery failure retains collection', {'github.event_name'=>'schedule', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled', 'steps.plan.outcome'=>'failure'}, [true, true, true, false]],
  ['manual default ignores paused automation', {'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe'}, [true, false, true, false]],
  ['manual collector only ignores paused automation', {'inputs.read_results'=>true, 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe'}, [true, true, false, false]],
  ['failed native checks mint nothing', {'inputs.apply'=>true, 'inputs.read_results'=>true, 'steps.native.outcome'=>'failure'}, [true, false, false, false]],
  ['cancelled run mints nothing', {'inputs.apply'=>true, 'inputs.read_results'=>true, 'cancelled'=>true}, [true, false, false, false]]
]
trusted_run = {'github.event_name'=>'workflow_run', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>'enabled', 'vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'enabled'}
sync_cases << ['publisher completion default off', {'github.event_name'=>'workflow_run'}, [false, false, false, false]]
sync_cases << ['publisher completion result only', trusted_run.merge('vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>''), [true, true, false, false]]
sync_cases << ['paused observation remains hourly', trusted_run.merge('vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe', 'vars.MATHESIS_LEAN4HUMAN_RESULTS_AUTOMATION'=>''), [false, false, false, false]]
sync_cases << ['publisher completion only collects while delivery paused', trusted_run.merge('vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe'), [true, true, false, false]]
sync_cases << ['trusted publisher completion', trusted_run, [true, true, true, true]]
sync_cases << ['trusted manual publisher completion', trusted_run.merge('github.event.workflow_run.event'=>'workflow_dispatch'), [true, true, true, true]]
sync_cases << ['configured default branch', trusted_run.merge('github.event.repository.default_branch'=>'develop', 'github.ref'=>'refs/heads/develop', 'github.event.workflow_run.head_branch'=>'develop'), [true, true, true, true]]
[
  {'github.repository'=>'fork/mathesis-catalog'}, {'github.ref'=>'refs/heads/feature'},
  {'github.event.workflow_run.head_repository.full_name'=>'fork/mathesis-catalog'},
  {'github.event.workflow_run.head_branch'=>'feature'}, {'github.event.workflow_run.conclusion'=>'failure'},
  {'github.event.workflow_run.event'=>'pull_request'}, {'github.event_name'=>'pull_request'}
].each_with_index { |overrides, i| sync_cases << ["untrusted completion #{i}", trusted_run.merge(overrides), [false, false, false, false]] }
%w[workflow_dispatch schedule].each do |event|
  sync_cases << ["untrusted #{event} ref", trusted_run.merge('github.event_name'=>event, 'github.ref'=>'refs/tags/untrusted', 'inputs.apply'=>true, 'inputs.read_results'=>true), [false, false, false, false]]
  sync_cases << ["fork #{event}", trusted_run.merge('github.event_name'=>event, 'github.repository'=>'fork/mathesis-catalog', 'inputs.apply'=>true, 'inputs.read_results'=>true), [false, false, false, false]]
end
[
  {'github.ref'=>'refs/heads/feature'},
  {'github.event.workflow_run.head_repository.full_name'=>'fork/mathesis-catalog'},
  {'github.event.workflow_run.head_branch'=>'feature'},
  {'github.event.workflow_run.conclusion'=>'failure'}
].each_with_index do |overrides, i|
  sync_cases << ["untrusted paused collector completion #{i}", trusted_run.merge('vars.MATHESIS_LEAN4HUMAN_SYNC_AUTOMATION'=>'observe').merge(overrides), [false, false, false, false]]
end
sync_cases.each do |name, overrides, expected|
  context = sync_context.merge(overrides)
  job = sync_condition(sync_job.fetch('if'), context)
  mint_read = job && sync_condition(result_mint.fetch('if'), context)
  context['steps.result_state.outcome'] = 'skipped' unless mint_read
  read = job && sync_condition(result_reader.fetch('if'), context)
  plan = job && sync_condition(sync_plan.fetch('if'), context)
  context['steps.plan.outcome'] = 'skipped' unless plan
  mint_send = job && sync_condition(sync_mint.fetch('if'), context)
  context['steps.state.outcome'] = 'skipped' unless mint_send
  send = job && sync_condition(sync_sender.fetch('if'), context)
  raise "#{name}: sync capability gates differ" unless [job, mint_read, plan, mint_send] == expected && read == mint_read && send == mint_send
end
failed_mint = sync_context.merge('inputs.apply'=>true, 'inputs.read_results'=>true, 'steps.result_state.outcome'=>'failure')
raise 'failed result App mint must not run the reader or suppress selected sender work' unless
  !sync_condition(result_reader.fetch('if'), failed_mint) && sync_condition(sync_plan.fetch('if'), failed_mint) &&
  sync_condition(sync_mint.fetch('if'), failed_mint)
failed_mint = sync_context.merge('inputs.apply'=>true, 'inputs.read_results'=>true, 'steps.state.outcome'=>'failure')
raise 'failed sender App mint must not run reconcile or change result collection' unless
  !sync_condition(sync_sender.fetch('if'), failed_mint) && sync_condition(result_mint.fetch('if'), failed_mint) &&
  sync_condition(result_reader.fetch('if'), failed_mint)
puts "Lean4Human sync: #{sync_cases.length} activation, trust, secret-free plan and independent failure cases passed."

# Execute the actual workflow dispatch shell through the existing launcher with
# an inert argument recorder. No receiver, provider or GitHub call is possible.
Tempfile.create(['mathesis-sync-command-', '.rb']) do |file|
  file.write("#!#{RbConfig.ruby}\nrequire 'json'\nputs JSON.generate(ARGV)\n")
  # Close the writer before exec; flushing still leaves the executable open for writing.
  file.close
  File.chmod(0700, file.path)
  common_env = {
    'PATH' => ENV.fetch('PATH'), 'MATHESIS_CATALOG_CONTROL_BINARY' => file.path,
    'SYNC_LIMIT' => '3', 'SYNC_MAX_IN_FLIGHT' => '10', 'RUNNER_TEMP' => '/tmp/sync validation'
  }
  report_args = ['--report', '/tmp/sync validation/lean4human-sync.json']
  shell_cases = [
    ['observe', '', ['lean4human-sync', 'observe', '--apply', '--limit', '3'] + report_args],
    ['observe', 'original identity; $(false)', ['lean4human-sync', 'observe', '--apply', '--limit', '3', '--identity', 'original identity; $(false)'] + report_args],
    ['reconcile', '', ['lean4human-sync', 'reconcile', '--apply', '--limit', '3', '--max-in-flight', '10'] + report_args],
    ['reconcile', 'original-id', nil], ['unknown', '', nil], ['', '', nil]
  ]
  parsed_argv = lambda do |output|
    JSON.parse(output)
  rescue JSON::ParserError
    nil
  end
  diagnostic = ->(output, error, status) { "status=#{status.inspect}, stdout=#{output.inspect}, stderr=#{error.inspect}, ruby=#{RbConfig.ruby.inspect} (#{RUBY_VERSION})" }
  shell_cases.each do |mode, identity, expected|
    env = common_env.merge('SYNC_MODE' => mode, 'SYNC_IDENTITY' => identity)
    output, error, status = Open3.capture3(env, 'bash', '-e', '-o', 'pipefail', '-c', sync_sender.fetch('run'), unsetenv_others: true)
    if expected
      raise "sync #{mode.inspect} identity #{identity.inspect}: original command arguments changed (#{diagnostic.call(output, error, status)})" unless
        status.success? && error.empty? && parsed_argv.call(output) == expected
    else
      raise "invalid sync mode #{mode.inspect}/identity #{identity.inspect} reached a command (#{diagnostic.call(output, error, status)})" unless
        status.exitstatus == 2 && output.empty? && error.include?('Unsupported sync mode')
    end
  end
  output, error, status = Open3.capture3(common_env.merge('RESULT_LIMIT' => '10'), 'bash', '-e', '-o', 'pipefail', '-c', result_reader.fetch('run'), unsetenv_others: true)
  raise "public collector must run once with its own bound and no sender arguments (#{diagnostic.call(output, error, status)})" unless status.success? && error.empty? &&
    parsed_argv.call(output) == ['lean4human-sync', 'read-results', '--apply', '--limit', '10', '--report', '/tmp/sync validation/lean4human-results.json']
  puts "Lean4Human sync: #{shell_cases.length + 1} actual observe/reconcile/public-collector shell dispatch and rejection cases passed."
end
workflows = [workflow, engineering, sync, YAML.load_file('.github/workflows/native-controls.yml'), YAML.load_file('controls/collection-pages.yml')]
steps = workflows.flat_map { |w| w['jobs'].values.flat_map { |job| job.fetch('steps', []) } }
steps.each do |step|
  if step['uses']
    raise "action is not pinned: #{step['uses']}" unless step['uses'].match?(/@[0-9a-f]{40}$/)
  end
  next unless step['run']
  Tempfile.create(['mathesis-workflow-', '.sh'], ENV['TMPDIR']) do |file|
    file.write(step['run'])
    file.flush
    output, status = Open3.capture2e('bash', '-n', file.path)
    raise "#{step['name']}: #{output}" unless status.success?
  end
end
Dir['scripts/*.sh'].each do |script|
  output, status = Open3.capture2e('bash', '-n', script)
  raise "#{script}: #{output}" unless status.success?
end
puts 'Workflow YAML, triggers, permissions, fresh downstream App routing, action pins and every shell block/script passed.'
