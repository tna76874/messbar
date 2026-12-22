//! `<Document>` files: data sets with columns, one value per line.

use crate::xml::Node;
use crate::{default_plot, Column, DataSet, Plot, Project};

pub fn project(root: &Node) -> Project {
    let mut datasets = vec![];
    let mut active = 0;
    let mut empty: Vec<String> = vec![];
    // Graph lines as pairs of column ids, in file order.
    let mut graphs = vec![];
    root.descendants("GraphPlotTraceIDPairs", &mut graphs);
    let graphs: Vec<Vec<(u64, u64)>> = graphs.iter().map(|g| pairs(&g.text)).collect();

    let mut sets: Vec<&Node> = root.all("DataSet").collect();
    sets.sort_by_key(|s| s.text_of("DataSetPosition").parse::<i64>().unwrap_or(0));
    for set in sets {
        let mut ids = vec![];
        let mut columns = vec![];
        for c in set.all("DataColumn") {
            let column = Column {
                name: c.text_of("DataObjectName").to_string(),
                symbol: c.text_of("DataObjectShortName").to_string(),
                unit: c.text_of("ColumnUnits").to_string(),
                values: c.child("ColumnCells").map_or(vec![], |c| cells(&c.text)),
            };
            if column.values.iter().any(Option::is_some) {
                ids.push(c.text_of("ID").parse::<u64>().unwrap_or(0));
                columns.push(column);
            } else if !column.name.is_empty() && !empty.contains(&column.name) {
                empty.push(column.name);
            }
        }
        if columns.is_empty() {
            continue;
        }
        let index = |id: u64| ids.iter().position(|&i| i == id);
        let mut plots: Vec<Plot> = vec![];
        for graph in &graphs {
            for &(x, y) in graph {
                let (Some(x), Some(y)) = (index(x), index(y)) else {
                    continue;
                };
                match plots.iter_mut().find(|p| p.x == x) {
                    Some(p) if p.y.contains(&y) => {}
                    Some(p) => p.y.push(y),
                    None => plots.push(Plot { x, y: vec![y] }),
                }
            }
        }
        if plots.is_empty() {
            plots = default_plot(&columns);
        }
        if set.text_of("DataSetLatest") == "1" {
            active = datasets.len();
        }
        datasets.push(DataSet {
            name: set.text_of("DataSetName").to_string(),
            columns,
            plots,
        });
    }
    let mut notes = vec![];
    if !empty.is_empty() && !datasets.is_empty() {
        notes.push(format!(
            "Ohne Werte in der Datei (berechnet oder nicht gemessen): {}",
            empty.join(", ")
        ));
    }
    Project {
        format: "document",
        datasets,
        active,
        notes,
    }
}

/// `count x y x y …`
fn pairs(text: &str) -> Vec<(u64, u64)> {
    let ids: Vec<u64> = text
        .split_whitespace()
        .skip(1)
        .filter_map(|t| t.parse().ok())
        .collect();
    ids.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

/// One value per line, with a line break before the first and after the last.
/// `Z1 1:` marks a missed value, `Z1 2:…` text.
fn cells(text: &str) -> Vec<Option<f64>> {
    let mut lines: Vec<&str> = text.lines().map(str::trim).collect();
    if lines.first() == Some(&"") {
        lines.remove(0);
    }
    while lines.last() == Some(&"") {
        lines.pop();
    }
    lines
        .iter()
        .map(|l| l.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect()
}
