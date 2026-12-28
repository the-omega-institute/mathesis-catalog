//! Stateless, credential-free source preparation. No network, provider or ledger.
use mathesis_catalog_control::{common::*, paper_pipeline::onprem};
use std::io::Read;

fn main() -> Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(onprem::LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure(bytes.len() as u64 <= onprem::LIMIT, "packet exceeds bound")?;
    let result = onprem::compute(&bytes)?;
    serde_json::to_writer(std::io::stdout(), &result)?;
    Ok(())
}
