//! Parts as files: STL and 3MF for 3D printing, DXF for laser and water cutting.

use super::shape::{facing, Solid};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use zip::write::SimpleFileOptions;

/// So that the smallest x, y and z are 0, the way printers like it.
fn moved(solid: &Solid) -> Vec<[f64; 3]> { solid.points.iter().map(|p| [0, 1, 2].map(|k| p[k] - solid.low[k])).collect() }

pub fn stl(solid: &Solid) -> Vec<u8> {
    let points = moved(solid);
    let mut out = vec![0u8; 80];
    out[..21].copy_from_slice(b"Sizes in millimetres.");
    out.extend((solid.sides.len() as u32).to_le_bytes());
    for s in &solid.sides {
        for v in std::iter::once(facing(&points, s).0).chain(s.iter().map(|n| points[*n as usize])).flatten() { out.extend((v as f32).to_le_bytes()); }
        out.extend([0, 0]);
    }
    out
}

fn escaped(text: &str) -> String { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").chars().filter(|c| !c.is_control()).collect() }

pub fn three_mf(solid: &Solid, name: &str) -> Result<Vec<u8>, String> {
    let mut model = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\"><metadata name=\"Title\">{0}</metadata><resources><object id=\"1\" type=\"model\" name=\"{0}\"><mesh><vertices>", escaped(name));
    // Only points that are used, because readers count them.
    let points = moved(solid);
    let mut number = vec![u32::MAX; points.len()];
    let mut next = 0;
    for n in solid.sides.iter().flatten() {
        if number[*n as usize] != u32::MAX { continue }
        number[*n as usize] = next;
        next += 1;
        let [x, y, z] = points[*n as usize];
        let _ = write!(model, "<vertex x=\"{x:.5}\" y=\"{y:.5}\" z=\"{z:.5}\"/>");
    }
    model += "</vertices><triangles>";
    for s in &solid.sides { let [a, b, c] = s.map(|n| number[n as usize]); let _ = write!(model, "<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"/>"); }
    model += "</triangles></mesh></object></resources><build><item objectid=\"1\"/></build></model>";
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, text) in [
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>"),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>"),
        ("3D/3dmodel.model", &model),
    ] {
        zip.start_file(path, SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// The cut lines of a flat part, or nothing when it isn't flat.
pub fn dxf(solid: &Solid) -> Option<String> {
    let mut out = String::from("0\r\nSECTION\r\n2\r\nHEADER\r\n9\r\n$ACADVER\r\n1\r\nAC1009\r\n0\r\nENDSEC\r\n0\r\nSECTION\r\n2\r\nENTITIES\r\n");
    for ring in solid.outline.as_ref()? {
        out += "0\r\nPOLYLINE\r\n8\r\nCUT\r\n66\r\n1\r\n10\r\n0.0\r\n20\r\n0.0\r\n30\r\n0.0\r\n70\r\n1\r\n";
        for [x, y] in ring { let _ = write!(out, "0\r\nVERTEX\r\n8\r\nCUT\r\n10\r\n{:.4}\r\n20\r\n{:.4}\r\n30\r\n0.0\r\n", x - solid.low[0], y - solid.low[1]); }
        out += "0\r\nSEQEND\r\n8\r\nCUT\r\n";
    }
    out += "0\r\nENDSEC\r\n0\r\nEOF\r\n";
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use crate::apps::cad::shape::{build, tests::{block, step}, Kind};

    fn plate() -> Solid { build(&[], &[block("40", "20", "3"), step(Kind::Round, true, &[("across", "8"), ("height", "3")])]).unwrap() }

    #[test]
    fn an_stl_file_has_every_triangle() { let s = plate(); assert_eq!(stl(&s).len(), 84 + 50 * s.sides.len()); }

    #[test]
    fn a_3mf_file_names_the_part() {
        let bytes = three_mf(&plate(), "A & B").unwrap();
        assert!({ let mut text = String::new(); zip::ZipArchive::new(Cursor::new(bytes)).unwrap().by_name("3D/3dmodel.model").unwrap().read_to_string(&mut text).unwrap(); text }.contains("name=\"A &amp; B\""));
    }

    #[test]
    fn a_dxf_file_has_every_cut() { assert_eq!(dxf(&plate()).unwrap().matches("POLYLINE").count(), 2); }

    #[test]
    fn a_part_that_isnt_flat_has_no_dxf() { assert!(dxf(&build(&[], &[step(Kind::Ball, false, &[("across", "8")])]).unwrap()).is_none()); }
}
