//! Self-made files in the shape of the real ones, plus an optional run over a
//! folder of real files: `MESSBAR_BEISPIELE=<ordner> cargo test -p messbar-import`.

use messbar_import::{read, Plot};

const DOC: &str = r#"<Document>
  <Version>3.15</Version>
  <FileName>Kraft & Weg.cmbl</FileName>
  <DataSet><ID>20 </ID><DataSetName>Zweite</DataSetName><DataSetPosition>2</DataSetPosition><DataSetLatest>1</DataSetLatest>
    <DataColumn><ID>21 </ID><DataObjectName>Zeit</DataObjectName><DataObjectShortName>t</DataObjectShortName><ColumnUnits>s</ColumnUnits>
<ColumnCells>
0
0.5
1
</ColumnCells></DataColumn>
    <DataColumn><ID>22 </ID><DataObjectName>Temperatur</DataObjectName><DataObjectShortName>T</DataObjectShortName><ColumnUnits>°C</ColumnUnits>
<ColumnCells>
20.5
Z1 1:
2.1e1
</ColumnCells></DataColumn>
    <DataColumn><ID>23 </ID><DataObjectName>Rate</DataObjectName><ColumnUnits>K/s</ColumnUnits></DataColumn>
  </DataSet>
  <DataSet><ID>10 </ID><DataSetName>Erste</DataSetName><DataSetPosition>1</DataSetPosition>
    <DataColumn><ID>11 </ID><DataObjectName>U</DataObjectName><ColumnCells>
1

3
</ColumnCells></DataColumn>
    <DataColumn><ID>12 </ID><DataObjectName>I</DataObjectName><ColumnCells>
4
5
6
</ColumnCells></DataColumn>
  </DataSet>
  <Page><Graph><GraphPlotTraceIDPairs>2 12 11 99 98 </GraphPlotTraceIDPairs></Graph></Page>
</Document>"#;

const LAB: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<cassylab xml:lang="de-DE">
  <allchannels count="4">
    <channels count="2" runindex="1"><channel text="10°"><quantity>Index</quantity><values count="2"><value>1</value><value>2</value></values></channel><channel><quantity>Index</quantity><values count="0" /></channel></channels>
    <channels count="2" runindex="1"><channel><quantity>Zeit</quantity><symbol>t</symbol><unit>s</unit><values count="2"><value>0</value><value>1</value></values></channel><channel><quantity>Zeit</quantity><symbol>t</symbol><unit>s</unit><values count="1"><value>0</value></values></channel></channels>
    <channels count="2" runindex="1"><channel><quantity>Widerstand</quantity><symbol>R_A</symbol><unit>&amp;W</unit><values count="2"><value>5</value><value>NaN</value></values></channel><channel><quantity>Widerstand</quantity><symbol>R_A</symbol><unit>&amp;W</unit><values count="1"><value dec="2">7.25</value></values></channel></channels>
    <channels count="1" runindex="0"><channel><quantity>Beschleunigung</quantity><symbol>a</symbol><unit>m/s^2</unit><values count="1"><value>9.81</value></values></channel></channels>
  </allchannels>
  <allcurves count="1"><curves count="1"><curve x0="2" x1="0" y0="1" y1="0" /></curves></allcurves>
</cassylab>"#;

#[test]
fn document() {
    let p = read(DOC.as_bytes()).unwrap();
    assert_eq!(p.format, "document");
    let names: Vec<_> = p.datasets.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Erste", "Zweite"]);
    assert_eq!(p.active, 1, "latest data set first");
    // The graph of the file: U over I. Other sets get the default graph.
    assert_eq!(p.datasets[0].plots, [Plot { x: 1, y: vec![0] }]);
    assert_eq!(
        p.datasets[0].columns[0].values,
        [Some(1.0), None, Some(3.0)]
    );
    let t = &p.datasets[1];
    assert_eq!(t.plots, [Plot { x: 0, y: vec![1] }]);
    assert_eq!(t.columns[1].unit, "°C");
    assert_eq!(t.columns[1].values, [Some(20.5), None, Some(21.0)]);
    assert!(p.notes[0].contains("Rate"), "{:?}", p.notes);
}

#[test]
fn cassylab() {
    let p = read(LAB.as_bytes()).unwrap();
    assert_eq!((p.format, p.active, p.datasets.len()), ("cassylab", 1, 2));
    let d = &p.datasets[0];
    assert_eq!(d.name, "10°");
    assert_eq!(d.plots, [Plot { x: 1, y: vec![0] }]);
    let units: Vec<_> = d.columns.iter().map(|c| c.unit.as_str()).collect();
    assert_eq!(units, ["s", "Ω", "m/s²"]);
    assert_eq!(d.columns[1].symbol, "RA");
    assert_eq!(d.columns[1].values, [Some(5.0), None]);
    assert_eq!(p.datasets[1].name, "Messreihe 2");
    assert_eq!(p.datasets[1].columns[1].values, [Some(7.25)]);
}

/// Stored (uncompressed) deflate block.
fn stored(data: &[u8]) -> Vec<u8> {
    let mut v = vec![1];
    v.extend((data.len() as u16).to_le_bytes());
    v.extend((!(data.len() as u16)).to_le_bytes());
    v.extend(data);
    v
}

#[test]
fn containers_and_encoding() {
    let want = read(DOC.as_bytes()).unwrap();

    let mut gz = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 0];
    gz.extend(b"name.cmbl\0");
    gz.extend(stored(DOC.as_bytes()));
    gz.extend([0; 8]);
    assert_eq!(read(&gz).unwrap(), want);

    let mut tar = vec![];
    for (name, body) in [
        ("vstudm/videos/a.mp4", &[7u8; 700][..]),
        ("vstudm/data.udm", DOC.as_bytes()),
    ] {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
        h[148..156].fill(b' ');
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        tar.extend(h);
        tar.extend(body);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }
    tar.extend([0; 1024]);
    assert_eq!(read(&tar).unwrap(), want);
    assert!(read(&tar[..900]).is_err(), "truncated archive");

    let body = stored(LAB.as_bytes());
    let mut zip = b"PK\x03\x04".to_vec();
    zip.resize(30, 0);
    zip[26] = 1;
    zip.push(b'x');
    zip.extend(&body);
    let dir = zip.len();
    zip.extend(b"PK\x01\x02");
    zip.resize(dir + 46, 0);
    zip[dir + 10] = 8;
    zip[dir + 20..dir + 24].copy_from_slice(&(body.len() as u32).to_le_bytes());
    zip.extend(b"PK\x05\x06");
    let end = zip.len() - 4;
    zip.resize(end + 22, 0);
    zip[end + 16..end + 20].copy_from_slice(&(dir as u32).to_le_bytes());
    assert_eq!(read(&zip).unwrap(), read(LAB.as_bytes()).unwrap());

    let latin1: Vec<u8> = DOC.chars().map(|c| c as u8).collect();
    assert_eq!(read(&latin1).unwrap(), want);
}

#[test]
fn other_files_are_rejected_with_an_explanation() {
    for junk in [
        &b""[..],
        b"hello",
        b"<html></html>",
        b"\x1f\x8b",
        b"PK\x03\x04",
        b"\x89PNG",
    ] {
        assert!(!read(junk).unwrap_err().0.is_empty());
    }
    let settings = read(b"<Document><Version>3</Version></Document>").unwrap();
    assert!(settings.datasets.is_empty() && settings.notes[0].contains("Einstellungen"));
}

/// Real files are copyrighted and not part of the repository.
#[test]
fn real_files() {
    let Some(dir) = std::env::var_os("MESSBAR_BEISPIELE") else {
        return;
    };
    let mut dirs = vec![std::path::PathBuf::from(dir)];
    let (mut files, mut with_data, mut values) = (0, 0, 0usize);
    let mut failed = vec![];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !["cmbl", "gmbl", "qmbl", "gambl", "labx"].contains(&ext) {
                continue;
            }
            files += 1;
            match read(&std::fs::read(&path).unwrap()) {
                Err(e) => failed.push(format!("{}: {e}", path.display())),
                Ok(p) => {
                    with_data += usize::from(!p.datasets.is_empty());
                    for d in &p.datasets {
                        values += d.columns.iter().map(|c| c.values.len()).sum::<usize>();
                        for plot in &d.plots {
                            assert!(plot.x < d.columns.len(), "{}", path.display());
                            assert!(plot.y.iter().all(|&y| y < d.columns.len() && y != plot.x));
                        }
                    }
                }
            }
        }
    }
    println!("{files} files, {with_data} with data, {values} values");
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(files > 0, "no files found");
}
