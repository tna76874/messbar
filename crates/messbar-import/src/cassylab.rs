//! `<cassylab>` files: every quantity holds one list of values per run.

use crate::text::markup;
use crate::xml::Node;
use crate::{default_plot, Column, DataSet, Plot, Project};

pub fn project(root: &Node) -> Project {
    let channels: Vec<&Node> = root
        .child("allchannels")
        .map_or(vec![], |a| a.all("channels").collect());
    let runs = channels
        .iter()
        .map(|c| c.all("channel").count())
        .max()
        .unwrap_or(0);
    let active: usize = channels
        .first()
        .and_then(|c| c.number("runindex"))
        .unwrap_or(0);
    // Graph lines as pairs of channel indices.
    let mut curves = vec![];
    if let Some(all) = root.child("allcurves") {
        all.descendants("curve", &mut curves);
    }
    let curves: Vec<(usize, usize)> = curves
        .iter()
        .filter_map(|c| Some((c.number("x0")?, c.number("y0")?)))
        .collect();

    let mut datasets = vec![];
    let mut shown = 0;
    for run in 0..runs {
        let mut ids = vec![];
        let mut columns = vec![];
        // Channel 0 is the running number of the rows.
        for (id, group) in channels.iter().enumerate().skip(1) {
            let Some(c) = group.all("channel").nth(run) else {
                continue;
            };
            let values: Vec<Option<f64>> = c.child("values").map_or(vec![], |v| {
                v.all("value")
                    .map(|v| v.text.trim().parse::<f64>().ok().filter(|x| x.is_finite()))
                    .collect()
            });
            if values.iter().any(Option::is_some) {
                ids.push(id);
                columns.push(Column {
                    name: markup(c.text_of("quantity")),
                    symbol: markup(c.text_of("symbol")),
                    unit: markup(c.text_of("unit")),
                    values,
                });
            }
        }
        if columns.is_empty() {
            continue;
        }
        let index = |id: usize| ids.iter().position(|&i| i == id);
        let mut plots: Vec<Plot> = vec![];
        for &(x, y) in &curves {
            let (Some(x), Some(y)) = (index(x), index(y)) else {
                continue;
            };
            match plots.iter_mut().find(|p| p.x == x) {
                Some(p) if p.y.contains(&y) => {}
                Some(p) => p.y.push(y),
                None => plots.push(Plot { x, y: vec![y] }),
            }
        }
        if plots.is_empty() {
            plots = default_plot(&columns);
        }
        if run == active {
            shown = datasets.len();
        }
        let name = channels
            .first()
            .and_then(|c| c.all("channel").nth(run))
            .and_then(|c| c.attr("text"))
            .map(markup)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("Messreihe {}", run + 1));
        datasets.push(DataSet {
            name,
            columns,
            plots,
        });
    }
    Project {
        format: "cassylab",
        datasets,
        active: shown,
        notes: vec![],
    }
}
