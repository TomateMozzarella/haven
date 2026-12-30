use globset::{Glob, GlobSet, GlobSetBuilder};
use regex::RegexSet;
use std::path::Path;

use crate::error::{HavenError, Result};
use crate::model::{AdvancedFilterConfig, SymlinkPolicy};

/// Built-in one-click exclusion presets (similar to Acronis & Duplicati filters).
pub fn preset_patterns(preset: &str) -> &'static [&'static str] {
    match preset {
        "system_temp" => &[
            "**/$RECYCLE.BIN/**",
            "**/System Volume Information/**",
            "**/AppData/Local/Temp/**",
            "**/Temp/**",
            "**/*.tmp",
            "**/*.temp",
            "**/pagefile.sys",
            "**/hiberfil.sys",
            "**/swapfile.sys",
            "**/.Trash-*/**",
        ],
        "dev_caches" => &[
            "**/node_modules/**",
            "**/target/debug/**",
            "**/target/release/incremental/**",
            "**/.venv/**",
            "**/__pycache__/**",
            "**/.pytest_cache/**",
            "**/.gradle/caches/**",
            "**/.cargo/registry/cache/**",
            "**/dist/**",
            "**/.next/**",
        ],
        "browser_caches" => &[
            "**/Cache/**",
            "**/Code Cache/**",
            "**/GPUCache/**",
            "**/ShaderCache/**",
            "**/Service Worker/CacheStorage/**",
        ],
        "os_junk" => &[
            "**/.DS_Store",
            "**/Thumbs.db",
            "**/desktop.ini",
            "**/*.lnk",
        ],
        _ => &[],
    }
}

pub struct PathFilter {
    includes: Option<GlobSet>,
    excludes: GlobSet,
    regex_excludes: Option<RegexSet>,
    max_file_size_bytes: Option<u64>,
    skip_hidden_files: bool,
    skip_system_files: bool,
    symlink_policy: SymlinkPolicy,
}

impl PathFilter {
    pub fn build(
        include_patterns: &[String],
        exclude_patterns: &[String],
        presets: &[String],
    ) -> Result<Self> {
        Self::build_with_advanced(
            include_patterns,
            exclude_patterns,
            presets,
            &AdvancedFilterConfig::default(),
        )
    }

    pub fn build_with_advanced(
        include_patterns: &[String],
        exclude_patterns: &[String],
        presets: &[String],
        advanced: &AdvancedFilterConfig,
    ) -> Result<Self> {
        let includes = if include_patterns.is_empty() {
            None
        } else {
            let mut builder = GlobSetBuilder::new();
            for pat in include_patterns {
                let g = Glob::new(pat)
                    .map_err(|e| HavenError::Filter(format!("Invalid include glob '{pat}': {e}")))?;
                builder.add(g);
            }
            Some(
                builder
                    .build()
                    .map_err(|e| HavenError::Filter(e.to_string()))?,
            )
        };

        let mut ex_builder = GlobSetBuilder::new();
        for preset in presets {
            for pat in preset_patterns(preset) {
                let g = Glob::new(pat)
                    .map_err(|e| HavenError::Filter(format!("Preset glob error '{pat}': {e}")))?;
                ex_builder.add(g);
            }
        }
        for pat in exclude_patterns {
            let g = Glob::new(pat)
                .map_err(|e| HavenError::Filter(format!("Invalid exclude glob '{pat}': {e}")))?;
            ex_builder.add(g);
        }

        let excludes = ex_builder
            .build()
            .map_err(|e| HavenError::Filter(e.to_string()))?;

        let non_empty_regex: Vec<&str> = advanced
            .regex_exclude
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        let regex_excludes = if non_empty_regex.is_empty() {
            None
        } else {
            Some(
                RegexSet::new(&non_empty_regex)
                    .map_err(|e| HavenError::Filter(format!("Invalid exclude regex: {e}")))?,
            )
        };

        Ok(Self {
            includes,
            excludes,
            regex_excludes,
            max_file_size_bytes: advanced.max_file_size_bytes.filter(|b| *b > 0),
            skip_hidden_files: advanced.skip_hidden_files,
            skip_system_files: advanced.skip_system_files,
            symlink_policy: advanced.symlink_policy,
        })
    }

    pub fn symlink_policy(&self) -> SymlinkPolicy {
        self.symlink_policy
    }

    pub fn should_include(&self, path: &Path) -> bool {
        self.exclude_reason(path, None).is_none()
    }

    /// Convenience helper when only a relative path is available.
    pub fn exclude_reason(&self, rel_path: &Path, file_size: Option<u64>) -> Option<String> {
        self.exclude_reason_for(rel_path, rel_path, file_size)
    }

    /// Returns `Some(reason)` when a path should be excluded, or `None` when included.
    /// OS attributes (`HIDDEN`/`SYSTEM`) are inspected on `abs_path`, while glob/regex/include
    /// rules are matched strictly against `rel_path` (so parent directories like `Temp` outside
    /// the backup source root never accidentally exclude the entire source).
    pub fn exclude_reason_for(
        &self,
        abs_path: &Path,
        rel_path: &Path,
        file_size: Option<u64>,
    ) -> Option<String> {
        let normalized = rel_path.to_string_lossy().replace('\\', "/");

        if self.skip_hidden_files && is_hidden_path(abs_path, rel_path) {
            return Some("Hidden file".into());
        }
        if self.skip_system_files && is_system_path(abs_path) {
            return Some("System file".into());
        }
        if let (Some(limit), Some(sz)) = (self.max_file_size_bytes, file_size) {
            if sz > limit {
                return Some(format!("Exceeds max size ({limit} B)"));
            }
        }
        if self.excludes.is_match(&normalized) {
            return Some("Exclude glob / preset".into());
        }
        if let Some(ref rx) = self.regex_excludes {
            if rx.is_match(&normalized) {
                return Some("Regex exclude".into());
            }
        }
        if let Some(ref inc) = self.includes {
            if !inc.is_match(&normalized) {
                return Some("Not matching include pattern".into());
            }
        }
        None
    }

    /// Returns `Some(reason)` when an entire directory subtree should be skipped during traversal.
    /// Does NOT apply `includes` or `max_file_size_bytes`, so positive include rules still descend
    /// into non-excluded directories to match nested files (H19).
    pub fn exclude_dir_subtree_reason(&self, abs_path: &Path, rel_path: &Path) -> Option<String> {
        let normalized = rel_path.to_string_lossy().replace('\\', "/");
        if self.skip_hidden_files && is_hidden_path(abs_path, rel_path) {
            return Some("Hidden directory".into());
        }
        if self.skip_system_files && is_system_path(abs_path) {
            return Some("System directory".into());
        }
        if self.excludes.is_match(&normalized) || self.excludes.is_match(format!("{normalized}/")) {
            return Some("Exclude glob / preset".into());
        }
        if let Some(ref rx) = self.regex_excludes {
            if rx.is_match(&normalized) || rx.is_match(&format!("{normalized}/")) {
                return Some("Regex exclude".into());
            }
        }
        None
    }
}

fn is_hidden_path(abs_path: &Path, rel_path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        if let Ok(meta) = std::fs::symlink_metadata(abs_path) {
            if (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0 {
                return true;
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = abs_path;
    }
    rel_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.starts_with('.') && s != "." && s != "..")
        .unwrap_or(false)
}

fn is_system_path(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if (meta.file_attributes() & FILE_ATTRIBUTE_SYSTEM) != 0 {
                return true;
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_presets_and_custom_globs() {
        let filter = PathFilter::build(
            &[],
            &["**/*.log".into()],
            &["dev_caches".into(), "os_junk".into()],
        )
        .unwrap();
        assert!(!filter.should_include(Path::new("/proj/node_modules/pkg/index.js")));
        assert!(!filter.should_include(Path::new("C:\\Users\\demo\\Thumbs.db")));
        assert!(!filter.should_include(Path::new("/var/app.log")));
        assert!(filter.should_include(Path::new("/proj/src/main.rs")));
    }

    #[test]
    fn advanced_filters_enforce_regex_hidden_and_max_size() {
        let adv = AdvancedFilterConfig {
            max_file_size_bytes: Some(1024 * 1024),
            regex_exclude: vec![r"(?i)\.bak\d+$".into()],
            skip_hidden_files: true,
            skip_system_files: false,
            symlink_policy: SymlinkPolicy::StoreLink,
        };
        let filter = PathFilter::build_with_advanced(&[], &[], &[], &adv).unwrap();

        assert_eq!(
            filter.exclude_reason(Path::new("/home/user/.env"), Some(128)),
            Some("Hidden file".into())
        );
        assert_eq!(
            filter.exclude_reason(Path::new("/data/db.BAK01"), Some(128)),
            Some("Regex exclude".into())
        );
        assert!(filter
            .exclude_reason(Path::new("/data/video.mp4"), Some(5 * 1024 * 1024))
            .unwrap()
            .contains("Exceeds max size"));
        assert!(filter
            .exclude_reason(Path::new("/data/report.pdf"), Some(50_000))
            .is_none());
    }
}
