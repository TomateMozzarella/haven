use globset::{Glob, GlobSet, GlobSetBuilder};
use std::path::Path;

use crate::error::{HavenError, Result};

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
}

impl PathFilter {
    pub fn build(
        include_patterns: &[String],
        exclude_patterns: &[String],
        presets: &[String],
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

        Ok(Self { includes, excludes })
    }

    pub fn should_include(&self, path: &Path) -> bool {
        let normalized = path.to_string_lossy().replace('\\', "/");
        if self.excludes.is_match(&normalized) {
            return false;
        }
        if let Some(ref inc) = self.includes {
            return inc.is_match(&normalized);
        }
        true
    }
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
}
