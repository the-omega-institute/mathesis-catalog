//! Join a selected Git member to the actual published archive. Other members
//! may be binary; this does not claim a complete mathematical source reading.
use super::*;
const MEMBER_LIMIT: u64 = 4 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 128 * 1024 * 1024;

fn selected(reader: impl Read, digest: &str) -> Result<bool> {
    let mut bytes = Vec::new();
    reader.take(MEMBER_LIMIT + 1).read_to_end(&mut bytes)?;
    ensure(
        bytes.len() as u64 <= MEMBER_LIMIT,
        "published source member exceeds bound",
    )?;
    Ok(sha(&bytes) == digest)
}

pub(crate) fn matches(bytes: &[u8], path: &str, version: u64, digest: &str) -> Result<bool> {
    ensure(
        bytes.len() <= ARCHIVE_LIMIT,
        "published source archive exceeds bound",
    )?;
    let relative = relative(path, version)?;
    let wanted = |name: &str| name == path || name == relative;
    if bytes.starts_with(b"PK") {
        let count = bytes
            .windows(4)
            .enumerate()
            .rev()
            .find_map(|(i, magic)| {
                if magic != b"PK\x05\x06" || i + 22 > bytes.len() {
                    return None;
                }
                let comment = u16::from_le_bytes([bytes[i + 20], bytes[i + 21]]) as usize;
                (i + 22 + comment == bytes.len())
                    .then(|| u16::from_le_bytes([bytes[i + 10], bytes[i + 11]]) as usize)
            })
            .ok_or_else(|| Error::Invalid("published ZIP directory missing".into()))?;
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| Error::Invalid(format!("published ZIP source: {e}")))?;
        ensure(
            archive.len() == count && archive.len() <= ENTRIES,
            "published ZIP member count exceeds bound",
        )?;
        archive
            .validate_header_consistency()
            .map_err(|e| Error::Invalid(format!("published ZIP headers: {e}")))?;
        let mut names = BTreeMap::new();
        let mut found = false;
        let mut total = 0u64;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| Error::Invalid(format!("published ZIP member: {e}")))?;
            let name = std::str::from_utf8(entry.name_raw())
                .map_err(|_| Error::Invalid("published ZIP name is not UTF-8".into()))?
                .to_owned();
            let name = name.trim_end_matches('/');
            member_path(name)?;
            let directory = entry.is_dir();
            inventory(&mut names, name, directory)?;
            let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
            ensure(
                kind == 0 || kind == if directory { 0o040000 } else { 0o100000 },
                "published ZIP contains a link or special file",
            )?;
            total = total
                .checked_add(entry.size())
                .ok_or_else(|| Error::Invalid("published ZIP size overflow".into()))?;
            ensure(
                total <= TOTAL_LIMIT,
                "published ZIP expansion exceeds bound",
            )?;
            if !directory && wanted(name) {
                found |= selected(&mut entry, digest)?;
            }
        }
        return Ok(found);
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return tar_match(flate2::read::MultiGzDecoder::new(bytes), &wanted, digest);
    }
    if bytes.get(257..262) == Some(b"ustar") {
        return tar_match(bytes, &wanted, digest);
    }
    if readable(bytes)
        && std::str::from_utf8(bytes)
            .is_ok_and(|s| s.contains("\\documentclass") || s.contains("\\begin{document}"))
    {
        return Ok([TEX_MEMBER, LEGACY_TEX_MEMBER].contains(&relative) && sha(bytes) == digest);
    }
    Err(Error::Invalid(
        "published source archive format unsupported".into(),
    ))
}

fn tar_match(reader: impl Read, wanted: &dyn Fn(&str) -> bool, digest: &str) -> Result<bool> {
    let mut archive = tar::Archive::new(reader.take(TOTAL_LIMIT + ENTRIES as u64 * 1024 + 1));
    archive.set_ignore_zeros(true);
    let mut names = BTreeMap::new();
    let mut found = false;
    let mut total = 0u64;
    for (i, entry) in archive.entries()?.enumerate() {
        ensure(i < ENTRIES, "published tar member count exceeds bound")?;
        let mut entry = entry?;
        let name = std::str::from_utf8(entry.path_bytes().as_ref())
            .map_err(|_| Error::Invalid("published tar name is not UTF-8".into()))?
            .to_owned();
        let name = name.trim_end_matches('/');
        member_path(name)?;
        let kind = entry.header().entry_type();
        ensure(
            kind.is_file() || kind.is_dir(),
            "published tar contains a link or special file",
        )?;
        inventory(&mut names, name, kind.is_dir())?;
        total = total
            .checked_add(entry.size())
            .ok_or_else(|| Error::Invalid("published tar size overflow".into()))?;
        ensure(
            total <= TOTAL_LIMIT,
            "published tar expansion exceeds bound",
        )?;
        if kind.is_file() && wanted(name) {
            found |= selected(&mut entry, digest)?;
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn zip_fixture(source: &[u8]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("note.tex", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(source).unwrap();
        zip.start_file("figure.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&[0, 255, 0, 3]).unwrap();
        zip.finish().unwrap().into_inner()
    }
    #[test]
    fn actual_member_and_edition_are_required_even_when_git_and_metadata_agree() {
        let old = b"old complete source";
        let new = b"new complete source";
        let archive = zip_fixture(new);
        assert!(matches(&archive, "versions/v3/manuscript/note.tex", 3, &sha(new)).unwrap());
        assert!(matches(&archive, "manuscript/note.tex", 3, &sha(new)).unwrap());
        assert!(!matches(&archive, "manuscript/note.tex", 3, &sha(old)).unwrap());
        assert!(!matches(&archive, "other/note.tex", 3, &sha(new)).unwrap());
        assert!(matches(&archive, "versions/v2/manuscript/note.tex", 3, &sha(new)).is_err());
    }
    #[test]
    fn raw_tex_and_tar_gzip_keep_exact_member_names_and_bytes() {
        let source = b"\\documentclass{article}\n\\begin{document}Original source\\end{document}";
        assert!(matches(source, "versions/v2/manuscript/main.tex", 2, &sha(source)).unwrap());
        assert!(matches(source, "manuscript/manuscript.tex", 2, &sha(source)).unwrap());
        assert!(!matches(source, "manuscript/other.tex", 2, &sha(source)).unwrap());
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(source.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "v3/note.tex", source.as_slice())
            .unwrap();
        let tar = builder.into_inner().unwrap();
        assert!(matches(&tar, "manuscript/v3/note.tex", 3, &sha(source)).unwrap());
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(&tar).unwrap();
        assert!(matches(
            &gzip.finish().unwrap(),
            "manuscript/v3/note.tex",
            3,
            &sha(source)
        )
        .unwrap());
    }

    #[test]
    #[ignore = "requires the operator's real bank and sealed source stage"]
    fn real_bank_archive_binding() {
        let root = PathBuf::from(std::env::var_os("MATHESIS_BANK_ROOT").unwrap());
        let stage = PathBuf::from(std::env::var_os("MATHESIS_BANK_STAGE").unwrap());
        let banks = crate::paper_pipeline::whole::publication::bank::load(&root).unwrap();
        let plan = crate::common::read(&stage.join("plan.json")).unwrap();
        let works = crate::common::read(&stage.join("output/catalog/works.json")).unwrap();
        let mut withheld = BTreeMap::new();
        let mut checked = 0;
        for bank in banks {
            let work = works["works"]
                .as_array()
                .unwrap()
                .iter()
                .find(|w| w["work"] == bank["work"])
                .unwrap();
            if bank["version"] != work["current_version"] {
                continue;
            }
            let name = plan["mapping"][bank["work"].as_str().unwrap()]
                .as_str()
                .unwrap();
            let bytes = fs::read(
                stage
                    .join("output/papers")
                    .join(name)
                    .join("source.archive"),
            )
            .unwrap();
            assert_eq!(sha(&bytes), bank["archive_sha256"].as_str().unwrap());
            for entry in bank["entries"].as_array().unwrap() {
                checked += 1;
                if !matches(
                    &bytes,
                    entry["source"]["path"].as_str().unwrap(),
                    bank["version"].as_u64().unwrap(),
                    entry["source"]["sha256"].as_str().unwrap(),
                )
                .unwrap()
                {
                    *withheld
                        .entry(bank["work"].as_str().unwrap().to_owned())
                        .or_insert(0usize) += 1;
                }
            }
        }
        println!("{}", json!({"checked":checked,"withheld":withheld}));
        assert_eq!(
            withheld,
            BTreeMap::from([
                ("aks2610-twin-free-theta-separation".into(), 4),
                ("hardin-barker-a209723-edge-differences".into(), 3),
                ("hexagon-perp-line-counterexamples".into(), 5),
                ("okada-2020-premerged-determinant-nonpalindromic".into(), 9),
            ])
        );
    }
}
