//! The panel inside SolidCraft. It knows nothing about NABS: it shows the cells the connector
//! sends, and puts what a person does into the folder both share. `plugin.json` holds the texts.
wit_bindgen::generate!({ path: "wit", world: "panel-plugin" });

use craft::plugin::{
    clock, files, forms,
    types::{Datum, FieldFailure, PluginError, Value as Cell},
    ui::{
        self, ButtonSpec, Column, Declarations, DockZone, Layout, Node, PanelSpec, SelectionMode,
        Tab, TableSpec, UiEvent, Widget,
    },
};
use serde_json::{Value, json};

struct Plugin;

const PANEL: &str = "nabs";

impl exports::craft::plugin::entry::Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        let params: Value = serde_json::from_str(&params).map_err(|e| invalid("params", e))?;
        match entry.as_str() {
            "show" => show(&params["cells"])?,
            // The row of an attribute carries what its form needs.
            "edit" => {
                let row = params["row"].as_str().unwrap_or_default();
                let row: Value = serde_json::from_str(row).map_err(|e| invalid("row", e))?;
                forms::open("value", &row.to_string())?;
            }
            _ => {
                let request = json!({ "action": entry, "row": params["row"], "form": params });
                let name = format!("{}-{entry}.json", clock::now());
                files::write_file("connector", &name, request.to_string().as_bytes())?;
            }
        }
        Ok("{}".into())
    }
}

/// Replaces everything the panel shows. The connector names the cells, such as `/parts/0/sku`.
fn show(cells: &Value) -> Result<(), PluginError> {
    let cells: Vec<Datum> = cells
        .as_object()
        .into_iter()
        .flatten()
        .map(|(path, value)| Datum {
            path: path.clone(),
            value: match value {
                Value::Bool(flag) => Cell::Flag(*flag),
                Value::Number(number) => Cell::Number(number.as_f64().unwrap_or_default()),
                Value::String(text) => Cell::Text(text.clone()),
                _ => Cell::None,
            },
        })
        .collect();
    ui::clear_data(PANEL)?;
    ui::set_data(PANEL, &cells)
}

fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure {
        field: field.into(),
        reason: reason.to_string(),
    })
}

/// SolidCraft wants the declaration of `plugin.json` from the component too.
fn declared() -> Option<Declarations> {
    let manifest: Value = serde_json::from_str(include_str!(env!("PANEL_MANIFEST"))).ok()?;
    let panel = &manifest["runtime"]["ui"]["panels"][0];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let entry = |value: &Value| value.as_str().map(str::to_owned);
    let nodes = panel["layout"]["nodes"].as_array()?.iter().map(|node| {
        let widget = &node["widget"];
        let widget = if let Some(children) = widget["group"].as_array() {
            let child = |child: &Value| u32::try_from(child.as_u64()?).ok();
            Widget::Group(children.iter().filter_map(child).collect())
        } else if let Some(tabs) = widget["tabs"].as_array() {
            let tab = |tab: &Value| Tab {
                label: text(&tab["label"]),
                child: tab["child"]
                    .as_u64()
                    .and_then(|at| at.try_into().ok())
                    .unwrap_or(0),
            };
            Widget::Tabs(tabs.iter().map(tab).collect())
        } else if let Some(buttons) = widget["toolbar"].as_array() {
            let button = |button: &Value| ButtonSpec {
                label: text(&button["label"]),
                icon: entry(&button["icon"]),
                entry: text(&button["entry"]),
            };
            Widget::Toolbar(buttons.iter().map(button).collect())
        } else if widget["table"].is_object() {
            let table = &widget["table"];
            let column = |column: &Value| Column {
                key: text(&column["key"]),
                label: text(&column["label"]),
                unit: entry(&column["unit"]),
            };
            Widget::Table(TableSpec {
                bind: text(&table["bind"]),
                row_id: text(&table["row_id"]),
                columns: table["columns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(column)
                    .collect(),
                select: match table["select"].as_str() {
                    Some("single") => SelectionMode::Single,
                    _ => SelectionMode::None,
                },
                on_select: entry(&table["on_select"]),
                on_edit: entry(&table["on_edit"]),
            })
        } else {
            Widget::Text(text(&widget["text"]))
        };
        Node { widget }
    });
    Some(Declarations {
        ui_version: 1,
        panels: vec![PanelSpec {
            id: PANEL.into(),
            title: text(&panel["title"]),
            zones: vec![DockZone::Right, DockZone::Bottom],
            layout: Layout {
                root: 0,
                nodes: nodes.collect(),
            },
        }],
        workspaces: vec![],
    })
}

impl exports::craft::plugin::ui_provider::Guest for Plugin {
    fn describe() -> Declarations {
        declared().unwrap_or(Declarations {
            ui_version: 1,
            panels: vec![],
            workspaces: vec![],
        })
    }

    fn on_event(_: UiEvent) -> Result<(), PluginError> {
        Ok(())
    }

    fn on_enter(_: String) -> Result<(), PluginError> {
        Ok(())
    }

    fn on_exit(_: String) -> Result<(), PluginError> {
        Ok(())
    }
}

export!(Plugin);
