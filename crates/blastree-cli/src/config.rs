//! `.blastree.toml` (SPEC §9.3). Every key is optional; unknown keys are an
//! error so that typos do not silently change the analysis.

use std::path::Path;

use blastree_ast::{ParseOptions, PolicyOptions};
use blastree_diff::DiffOptions;
use blastree_graph::{EntryPointConfig, GraphOptions};
use blastree_report::ReportOptions;
use serde::Deserialize;

pub const FILE_NAME: &str = ".blastree.toml";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub analysis: AnalysisConfig,
    pub graph: GraphConfig,
    pub gates: GatesConfig,
    pub tests: TestsConfig,
    pub entry_points: EntryPointsConfig,
    pub typescript: TypeScriptConfig,
    pub python: PythonConfig,
    pub report: ReportConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnalysisConfig {
    pub max_file_bytes: Option<usize>,
    pub max_nodes: Option<usize>,
    pub exclude: Vec<String>,
    pub default_excludes: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphConfig {
    pub max_depth: Option<u32>,
    pub heuristic_candidate_limit: Option<usize>,
    pub stoplist_extra: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatesConfig {
    pub fail_on_breaking: Option<bool>,
    pub max_risk_score: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TestsConfig {
    pub patterns: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EntryPointsConfig {
    pub files: Vec<String>,
    pub decorators: Vec<String>,
    pub call_patterns: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TypeScriptConfig {
    pub tsconfig: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PythonConfig {
    pub source_roots: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReportConfig {
    pub show_cosmetic: Option<bool>,
    pub max_comment_chars: Option<usize>,
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if config.gates.max_risk_score.is_some_and(|s| s > 100) {
            return Err("gates.max_risk_score must be between 0 and 100".to_string());
        }
        if config.graph.max_depth == Some(0) {
            return Err("graph.max_depth must be at least 1".to_string());
        }
        Ok(config)
    }

    /// Reads `explicit` (which must exist) or, without it, `default` if it
    /// exists.
    pub fn load(explicit: Option<&Path>, default: Option<&Path>) -> Result<Self, String> {
        let path = match (explicit, default) {
            (Some(path), _) => path,
            (None, Some(path)) if path.is_file() => path,
            _ => return Ok(Self::default()),
        };
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("invalid configuration {}: {e}", path.display()))
    }

    pub fn policy(&self) -> PolicyOptions {
        let defaults = PolicyOptions::default();
        PolicyOptions {
            max_file_bytes: self
                .analysis
                .max_file_bytes
                .unwrap_or(defaults.max_file_bytes),
            default_excludes: self
                .analysis
                .default_excludes
                .unwrap_or(defaults.default_excludes),
        }
    }

    pub fn parse_options(&self) -> ParseOptions {
        let defaults = ParseOptions::default();
        ParseOptions {
            max_nodes: self.analysis.max_nodes.unwrap_or(defaults.max_nodes),
            ..defaults
        }
    }

    pub fn diff_options(&self) -> DiffOptions {
        DiffOptions::default()
    }

    pub fn graph_options(&self, max_depth_flag: Option<u32>) -> GraphOptions {
        let defaults = GraphOptions::default();
        GraphOptions {
            max_depth: max_depth_flag
                .or(self.graph.max_depth)
                .unwrap_or(defaults.max_depth),
            heuristic_candidate_limit: self
                .graph
                .heuristic_candidate_limit
                .unwrap_or(defaults.heuristic_candidate_limit),
            stoplist_extra: self.graph.stoplist_extra.clone(),
            test_patterns: self.tests.patterns.clone(),
            entry_points: EntryPointConfig {
                files: self.entry_points.files.clone(),
                decorators: self.entry_points.decorators.clone(),
                call_patterns: self.entry_points.call_patterns.clone(),
            },
            tsconfig: self.typescript.tsconfig.clone(),
            python_source_roots: self.python.source_roots.clone(),
        }
    }

    pub fn report_options(&self) -> ReportOptions {
        let defaults = ReportOptions::default();
        ReportOptions {
            show_cosmetic: self.report.show_cosmetic.unwrap_or(defaults.show_cosmetic),
            max_comment_chars: self
                .report
                .max_comment_chars
                .unwrap_or(defaults.max_comment_chars),
            link_base: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_example() {
        let config = Config::parse(
            r#"
[analysis]
max_file_bytes = 1048576
max_nodes = 50000
exclude = ["**/generated/**"]
default_excludes = true

[graph]
max_depth = 5
heuristic_candidate_limit = 5
stoplist_extra = ["handle"]

[gates]
fail_on_breaking = false
max_risk_score = 85

[tests]
patterns = ["**/*.test.ts", "tests/**"]

[entry_points]
files = ["src/server.ts"]
decorators = ["app.route", "router.get"]
call_patterns = ["app.get", "router.post"]

[typescript]
tsconfig = "tsconfig.json"

[python]
source_roots = [".", "src"]

[report]
show_cosmetic = false
max_comment_chars = 60000
"#,
        )
        .unwrap();
        assert_eq!(config.gates.max_risk_score, Some(85));
        assert_eq!(config.graph_options(Some(3)).max_depth, 3);
        assert_eq!(config.graph_options(None).max_depth, 5);
    }

    #[test]
    fn rejects_unknown_keys_and_bad_values() {
        assert!(Config::parse("[analysis]\nmax_bytes = 1\n").is_err());
        assert!(Config::parse("[unknown]\n").is_err());
        assert!(Config::parse("[gates]\nmax_risk_score = 101\n").is_err());
        assert!(Config::parse("").is_ok());
    }
}
