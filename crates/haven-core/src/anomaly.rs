use std::collections::HashMap;

use crate::model::FileEntry;

const RANSOMWARE_EXTENSIONS: &[&str] = &[
    ".locked",
    ".encrypted",
    ".enc",
    ".crypt",
    ".crypted",
    ".crypto",
    ".ransom",
    ".lockbit",
    ".akira",
    ".blackcat",
    ".conti",
    ".wannacry",
    ".wcry",
    ".ryuk",
];

#[derive(Debug, Clone)]
pub struct AnomalyReport {
    pub triggered: bool,
    pub modified_pct: f32,
    pub deleted_pct: f32,
    pub suspicious_ext_count: usize,
    pub summary: Option<String>,
}

/// Compare a new snapshot against the previous snapshot to detect potential ransomware
/// or mass accidental deletion before auto-pruning destroys clean history.
pub fn analyze_snapshot_anomaly(
    prev_files: &[FileEntry],
    new_files: &[FileEntry],
    threshold_pct: u8,
) -> AnomalyReport {
    let prev_regular: HashMap<&str, &FileEntry> = prev_files
        .iter()
        .filter(|f| !f.is_dir)
        .map(|f| (f.path.as_str(), f))
        .collect();

    let new_regular: HashMap<&str, &FileEntry> = new_files
        .iter()
        .filter(|f| !f.is_dir)
        .map(|f| (f.path.as_str(), f))
        .collect();

    // Always flag 100% disappearance of a non-empty previous snapshot, even for small folders (<10 files).
    if !prev_regular.is_empty() && new_regular.is_empty() {
        return AnomalyReport {
            triggered: true,
            modified_pct: 0.0,
            deleted_pct: 100.0,
            suspicious_ext_count: 0,
            summary: Some(format!(
                "Anomaly warning: all {} previously backed-up file(s) disappeared (100% deleted). Auto-prune suspended for safety.",
                prev_regular.len()
            )),
        };
    }

    // Need a meaningful baseline (at least 10 files) for percentage-based alerts.
    if prev_regular.len() < 10 {
        return AnomalyReport {
            triggered: false,
            modified_pct: 0.0,
            deleted_pct: 0.0,
            suspicious_ext_count: 0,
            summary: None,
        };
    }

    let mut deleted = 0usize;
    let mut modified = 0usize;
    for (path, old) in &prev_regular {
        match new_regular.get(path) {
            None => deleted += 1,
            Some(cur) => {
                let hash_changed = match (&old.file_hash, &cur.file_hash) {
                    (Some(a), Some(b)) => a != b,
                    _ => old.size != cur.size || old.modified_unix != cur.modified_unix,
                };
                if hash_changed {
                    modified += 1;
                }
            }
        }
    }

    let mut suspicious_ext_count = 0usize;
    for path in new_regular.keys() {
        if prev_regular.contains_key(path) {
            continue;
        }
        let lower = path.to_lowercase();
        if RANSOMWARE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext)) {
            suspicious_ext_count += 1;
        }
    }

    let base = prev_regular.len() as f32;
    let deleted_pct = (deleted as f32 / base) * 100.0;
    let modified_pct = (modified as f32 / base) * 100.0;
    let combined_pct = deleted_pct + modified_pct;
    let limit = f32::from(threshold_pct.clamp(10, 100));

    let triggered = combined_pct >= limit || suspicious_ext_count >= 5;
    let summary = if triggered {
        Some(format!(
            "Anomaly warning: {:.1}% modified, {:.1}% deleted, {} suspicious encrypted-extension file(s) (threshold {}%). Auto-prune suspended for safety.",
            modified_pct, deleted_pct, suspicious_ext_count, threshold_pct
        ))
    } else {
        None
    };

    AnomalyReport {
        triggered,
        modified_pct,
        deleted_pct,
        suspicious_ext_count,
        summary,
    }
}

/// Compute Shannon entropy (0.0 ..= 8.0 bits/byte) of a byte slice (encrypted payloads approach ~7.9+).
pub fn shannon_entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &b in data {
        counts[b as usize] += 1;
    }
    let len = data.len() as f64;
    let mut entropy = 0.0;
    for &c in &counts {
        if c > 0 {
            let p = c as f64 / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_file(path: &str, hash: &str) -> FileEntry {
        FileEntry {
            path: path.into(),
            is_dir: false,
            size: 1024,
            modified_unix: 1_700_000_000,
            modified_nsec: 0,
            inode: None,
            ctime_unix: None,
            ctime_nsec: 0,
            permissions: 0o644,
            chunks: vec![hash.into()],
            file_hash: Some(hash.into()),
            symlink_target: None,
        }
    }

    #[test]
    fn detects_mass_ransomware_renames_and_ignores_normal_edits() {
        let prev: Vec<FileEntry> = (0..20)
            .map(|i| mk_file(&format!("docs/file_{i}.docx"), &format!("h{i}")))
            .collect();

        // Normal edit: 2 out of 20 files changed (10%) -> safe
        let mut normal = prev.clone();
        normal[0].file_hash = Some("changed0".into());
        normal[1].file_hash = Some("changed1".into());
        let ok_rep = analyze_snapshot_anomaly(&prev, &normal, 50);
        assert!(!ok_rep.triggered);

        // Ransomware incident: 15 out of 20 renamed to .locked -> triggered!
        let mut attack = prev[..5].to_vec();
        for i in 5..20 {
            attack.push(mk_file(
                &format!("docs/file_{i}.docx.locked"),
                &format!("enc{i}"),
            ));
        }
        let alert = analyze_snapshot_anomaly(&prev, &attack, 50);
        assert!(alert.triggered);
        assert_eq!(alert.suspicious_ext_count, 15);
        assert!(alert.summary.unwrap().contains("Auto-prune suspended"));
    }

    #[test]
    fn shannon_entropy_distinguishes_plaintext_from_uniform_bytes() {
        assert_eq!(shannon_entropy(&[b'A'; 1024]), 0.0);
        let uniform: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
        assert!(shannon_entropy(&uniform) > 7.99);
    }
}
