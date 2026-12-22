//! Reads saved project files of other measurement programs.
//!
//! | Family | Files | Container |
//! |---|---|---|
//! | `document` | `.cmbl`, `.gmbl`, `.qmbl` | XML, sometimes gzip |
//! | `document` | `.gambl` | tar with an XML document and videos |
//! | `cassylab` | `.labx` | XML, sometimes zip |
//!
//! The content decides, not the file name. Only data is taken over: columns,
//! names, units, the assignment of columns to graphs and the recording
//! settings. Formulas are not evaluated; columns the file leaves empty are
//! reported in [`Project::notes`].

mod cassylab;
mod container;
mod document;
mod text;
mod xml;

use serde::Serialize;

/// One column of a table. `None`: no value in this row (missed or struck out).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    pub name: String,
    pub symbol: String,
    pub unit: String,
    pub values: Vec<Option<f64>>,
}

/// A graph of the original file: column indices within the data set.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plot {
    pub x: usize,
    pub y: Vec<usize>,
}

/// One run. Columns may differ in length (e.g. a time series and a spectrum).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DataSet {
    pub name: String,
    pub columns: Vec<Column>,
    pub plots: Vec<Plot>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Project {
    /// `"document"` or `"cassylab"`.
    pub format: &'static str,
    pub datasets: Vec<DataSet>,
    /// Data set to show first.
    pub active: usize,
    /// What the user should know about this file (German, for display).
    pub notes: Vec<String>,
}

/// Why a file cannot be read (German, for display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Read a project file from its bytes.
pub fn read(data: &[u8]) -> Result<Project, Error> {
    let bytes = container::unpack(data)?;
    let src = text::decode(&bytes);
    if !src.trim_start().starts_with('<') {
        return Err(Error(
            "Dieses Dateiformat kennt Messbar nicht. Lesbar sind .cmbl, .gmbl, .qmbl, .gambl und .labx. \
             Ältere .lab-Dateien im Herstellerprogramm öffnen und als .labx speichern."
                .into(),
        ));
    }
    let root = xml::parse(&src).ok_or_else(|| Error("Die Datei ist beschädigt.".into()))?;
    let mut project = match root.name.as_str() {
        "Document" => document::project(&root),
        "cassylab" => cassylab::project(&root),
        _ => {
            return Err(Error(
                "Die Datei ist keine Projektdatei eines unterstützten Messprogramms.".into(),
            ))
        }
    };
    if project.datasets.is_empty() {
        project
            .notes
            .push("Die Datei enthält nur Einstellungen, keine Messwerte.".into());
    }
    project.active = project.active.min(project.datasets.len().saturating_sub(1));
    Ok(project)
}

/// The usual graph if the file does not define one: first column against the
/// others of the same length.
fn default_plot(columns: &[Column]) -> Vec<Plot> {
    let Some(first) = columns.first() else {
        return vec![];
    };
    let y: Vec<usize> = (1..columns.len())
        .filter(|&i| columns[i].values.len() == first.values.len())
        .collect();
    if y.is_empty() {
        vec![]
    } else {
        vec![Plot { x: 0, y }]
    }
}
