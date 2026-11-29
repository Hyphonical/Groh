use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use toml::Value as TomlValue;

use crate::script::ConfigKind;
use crate::script::Meta;

// ── Types ────────────────────────────────────────────────────────────────────
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    #[default]
    Column,
    Row,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Source {
    path: PathBuf,
}

// ── Impls ────────────────────────────────────────────────────────────────────
impl Source {
    pub(crate) fn from_widget_name(name: &str) -> Self {
        Self {
            path: PathBuf::from(format!("{name}.groh")),
        }
    }

    pub(crate) fn resolve(&self, widgets_dir: &Path) -> PathBuf {
        widgets_dir.join(&self.path)
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Widget {
    pub(crate) id: String,
    pub(crate) source: Source,
}

#[rustfmt::skip]
#[derive(Debug, Clone)]
pub(crate) struct Board {
    pub(crate) name:      String,
    pub(crate) direction: Direction,
    pub(crate) widgets:   Vec<Widget>,
}

#[rustfmt::skip]
#[derive(Debug, Clone)]
pub(crate) struct LoadedConfig {
    pub(crate) rows:           usize,
    pub(crate) cols:           usize,
    pub(crate) areas:          Vec<String>,
    pub(crate) boards:         Vec<Board>,
    pub(crate) widget_configs: BTreeMap<String, BTreeMap<String, TomlValue>>,
}

impl LoadedConfig {
    pub(crate) fn widgets(&self) -> impl Iterator<Item = &Widget> {
        self.boards.iter().flat_map(|board| board.widgets.iter())
    }

    pub(crate) fn widget_config(&self, id: &str) -> Option<&BTreeMap<String, TomlValue>> {
        self.widget_configs.get(id)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[rustfmt::skip]
struct RawConfigFile {
    layout:  Vec<String>,
    boards:  BTreeMap<String, RawBoard>,
    #[serde(default)]
    widgets: BTreeMap<String, RawWidgetEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawBoard {
    List(Vec<String>),
    Table(RawBoardTable),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBoardTable {
    #[serde(default)]
    direction: Direction,
    widgets: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWidgetEntry {
    #[serde(default)]
    config: BTreeMap<String, TomlValue>,
}

// ── Functions ────────────────────────────────────────────────────────────────
pub(crate) fn load(path: &Path) -> Result<LoadedConfig, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let raw: RawConfigFile =
        toml::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;

    let mut boards = Vec::with_capacity(raw.boards.len());
    let mut ids = HashSet::new();
    for (name, spec) in raw.boards {
        if !is_valid_board_name(&name) {
            return Err(format!("{}: invalid board name {name}", path.display()));
        }
        let (direction, names) = match spec {
            RawBoard::List(names) => (Direction::Column, names),
            RawBoard::Table(table) => (table.direction, table.widgets),
        };
        let mut widgets = Vec::with_capacity(names.len());
        for widget_name in names {
            if !is_valid_widget_name(&widget_name) {
                return Err(format!(
                    "{}: board {name}: invalid widget name {widget_name}",
                    path.display()
                ));
            }
            ids.insert(widget_name.clone());
            widgets.push(Widget {
                id: widget_name.clone(),
                source: Source::from_widget_name(&widget_name),
            });
        }
        boards.push(Board {
            name,
            direction,
            widgets,
        });
    }

    let (rows, cols, areas) = validate_layout(&raw.layout, &boards)
        .map_err(|err| format!("{}: {err}", path.display()))?;

    let mut widget_configs = BTreeMap::new();
    for (id, entry) in raw.widgets {
        if !ids.contains(&id) {
            return Err(format!(
                "{}: orphan config table [widgets.{id}.config]",
                path.display()
            ));
        }
        widget_configs.insert(id, entry.config);
    }

    Ok(LoadedConfig {
        rows,
        cols,
        areas,
        boards,
        widget_configs,
    })
}

// ── Helpers ──────────────────────────────────────────────────────────────────
fn is_valid_board_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != "auto"
        && name != "span"
        && name != "default"
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_valid_widget_name(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.contains(['/', '\\'])
        && name != "."
        && name != ".."
        && !name.ends_with(".groh")
}

fn validate_layout(
    layout: &[String],
    boards: &[Board],
) -> Result<(usize, usize, Vec<String>), String> {
    if layout.is_empty() {
        return Err("layout cannot be empty".to_string());
    }

    let mut grids = Vec::with_capacity(layout.len());
    let mut cols = 0usize;
    for (row_index, row) in layout.iter().enumerate() {
        let cells: Vec<String> = row.split_whitespace().map(str::to_string).collect();
        if cells.is_empty() {
            return Err(format!("layout row {} is empty", row_index + 1));
        }
        if row_index == 0 {
            cols = cells.len();
        } else if cells.len() != cols {
            return Err(format!(
                "layout row {} has {} columns, expected {cols}",
                row_index + 1,
                cells.len()
            ));
        }
        grids.push(cells);
    }

    let mut bounds: HashMap<&str, (usize, usize, usize, usize, usize)> = HashMap::new();
    for (r, row) in grids.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if cell == "." {
                continue;
            }
            let entry = bounds.entry(cell.as_str()).or_insert((r, c, r, c, 0));
            entry.0 = entry.0.min(r);
            entry.1 = entry.1.min(c);
            entry.2 = entry.2.max(r);
            entry.3 = entry.3.max(c);
            entry.4 += 1;
        }
    }

    for (name, (min_r, min_c, max_r, max_c, count)) in &bounds {
        let area = (max_r - min_r + 1) * (max_c - min_c + 1);
        if *count != area {
            return Err(format!(
                "layout area {name} is not one rectangle ({count} cells for a {area}-cell box)"
            ));
        }
    }

    let board_names: HashSet<&str> = boards.iter().map(|board| board.name.as_str()).collect();
    for name in bounds.keys() {
        if !board_names.contains(name) {
            return Err(format!("layout area {name} has no entry in [boards]"));
        }
    }
    for board in boards {
        if !bounds.contains_key(board.name.as_str()) {
            return Err(format!(
                "board {} in [boards] is not placed in layout",
                board.name
            ));
        }
    }

    let areas: Vec<String> = grids.iter().map(|row| row.join(" ")).collect();
    Ok((grids.len(), cols, areas))
}

pub(crate) fn validate_instance(
    id: &str,
    meta: &Meta,
    values: Option<&BTreeMap<String, TomlValue>>,
) -> Result<serde_json::Value, String> {
    let empty = BTreeMap::new();
    let values = values.unwrap_or(&empty);

    for key in values.keys() {
        if !meta.config.contains_key(key) {
            return Err(format!("widget {id}: unknown config key {key}"));
        }
    }

    let mut resolved = serde_json::Map::new();
    for (key, spec) in &meta.config {
        let provided = values.get(key);
        if provided.is_none() && spec.required {
            return Err(format!("widget {id}: missing required config key {key}"));
        }
        if let Some(value) = provided {
            check_type(id, key, spec.kind, value)?;
            let json = serde_json::to_value(value)
                .map_err(|err| format!("widget {id}: config key {key}: {err}"))?;
            resolved.insert(key.clone(), json);
        } else if let Some(fallback) = &spec.fallback {
            resolved.insert(key.clone(), fallback.clone());
        }
    }
    Ok(serde_json::Value::Object(resolved))
}

fn check_type(id: &str, key: &str, kind: ConfigKind, value: &TomlValue) -> Result<(), String> {
    let ok = match kind {
        ConfigKind::String => value.is_str(),
        ConfigKind::Number => value.as_float().is_some() || value.as_integer().is_some(),
        ConfigKind::Bool => value.is_bool(),
        ConfigKind::List => value
            .as_array()
            .is_some_and(|items| items.iter().all(TomlValue::is_str)),
    };
    if ok {
        Ok(())
    } else {
        Err(format!("widget {id}: config key {key} should be a {kind}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boards(names: &[&str]) -> Vec<Board> {
        names
            .iter()
            .map(|name| Board {
                name: (*name).to_string(),
                direction: Direction::Column,
                widgets: Vec::new(),
            })
            .collect()
    }

    fn must_err(result: Result<(usize, usize, Vec<String>), String>) -> String {
        match result {
            Ok(_) => panic!("expected layout error"),
            Err(err) => err,
        }
    }

    fn must_ok(result: Result<(usize, usize, Vec<String>), String>) -> (usize, usize, Vec<String>) {
        match result {
            Ok(value) => value,
            Err(err) => panic!("unexpected layout error: {err}"),
        }
    }

    #[test]
    fn layout_rejects_empty() {
        assert!(validate_layout(&[], &[]).is_err());
        assert!(validate_layout(&["  ".to_string()], &[]).is_err());
    }

    #[test]
    fn layout_rejects_ragged_rows() {
        let err = must_err(validate_layout(
            &["c c".to_string(), "c".to_string()],
            &boards(&["c"]),
        ));
        assert!(err.contains("row 2"), "err: {err}");
    }

    #[test]
    fn layout_rejects_non_rectangle() {
        let err = must_err(validate_layout(
            &["c c".to_string(), "c .".to_string()],
            &boards(&["c"]),
        ));
        assert!(err.contains("not one rectangle"), "err: {err}");
    }

    #[test]
    fn layout_rejects_missing_and_orphan_boards() {
        assert!(
            must_err(validate_layout(&["c".to_string()], &[])).contains("no entry in [boards]")
        );
        assert!(
            must_err(validate_layout(&["c".to_string()], &boards(&["c", "x"])))
                .contains("not placed")
        );
    }

    #[test]
    fn layout_accepts_rectangles_and_dots() {
        let (rows, cols, areas) = must_ok(validate_layout(
            &["c c . w".to_string(), "c c . w".to_string()],
            &boards(&["c", "w"]),
        ));
        assert_eq!((rows, cols), (2, 4));
        assert_eq!(areas, ["c c . w", "c c . w"]);
    }

    #[test]
    fn names_validate() {
        assert!(is_valid_board_name("c"));
        assert!(is_valid_board_name("weather-1"));
        assert!(!is_valid_board_name("."));
        assert!(!is_valid_board_name("auto"));
        assert!(!is_valid_board_name("has space"));
        assert!(is_valid_widget_name("Weather"));
        assert!(!is_valid_widget_name("a/b"));
        assert!(!is_valid_widget_name("Weather.groh"));
        assert!(!is_valid_widget_name(""));
    }
}
