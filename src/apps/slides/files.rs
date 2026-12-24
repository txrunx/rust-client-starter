//! Writes PowerPoint and PDF files.

use super::draw::{draw, flat, is_right, row_color, row_ink, Shape, Side, Table, Text, HEIGHT, WIDTH};
use super::{Look, Slide};
use crate::paper::{rgb, unsupported, width};
use encoding_rs::WINDOWS_1252;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

type Done<T> = Result<T, String>;

const NAMES: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TREE: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;
const COLORS: &str = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;

/// Safe inside XML. Some control letters are not allowed there at all.
fn safe(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .map(|c| match c { '&' => "&amp;".into(), '<' => "&lt;".into(), '>' => "&gt;".into(), '"' => "&quot;".into(), c => c.to_string() }).collect()
}

/// PowerPoint counts 12700 steps in a point.
fn emu(points: f32) -> i64 { (f64::from(points) * 12700.0).round() as i64 }
fn hex(color: &str) -> &str { color.trim_start_matches('#') }
fn place(left: f32, top: f32, wide: f32, tall: f32) -> String { format!(r#"<a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#, emu(left), emu(top), emu(wide), emu(tall)) }
fn fill(color: &str) -> String { format!(r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#, hex(color)) }

fn run(text: &str, size: f32, bold: bool, color: &str) -> String {
    format!(r#"<a:r><a:rPr lang="en-US" sz="{}" b="{}" dirty="0">{}<a:latin typeface="Arial"/><a:cs typeface="Arial"/></a:rPr><a:t>{}</a:t></a:r>"#, (size * 100.0).round(), u8::from(bold), fill(color), safe(text))
}

fn text_shape(t: &Text, id: usize) -> String {
    let side = match t.side { Side::Left => "l", Side::Right => "r" };
    let paragraphs: String = t.paragraphs.iter().enumerate().map(|(n, p)| {
        let point = t.points.as_ref().map_or("<a:buNone/>".into(), |c| format!(r#"<a:buClr><a:srgbClr val="{}"/></a:buClr><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/>"#, hex(c)));
        let above = if n == 0 { 0.0 } else { t.gap() };
        format!(r#"<a:p><a:pPr marL="{0}" indent="-{0}" algn="{side}"><a:lnSpc><a:spcPct val="100000"/></a:lnSpc><a:spcBef><a:spcPts val="{1}"/></a:spcBef>{point}</a:pPr>{2}</a:p>"#, emu(t.indent()), (above * 100.0).round(), run(p, t.size, t.bold, &t.color)).replace("indent=\"-0\"", "indent=\"0\"")
    }).collect();
    let (is_box, kind) = if t.is_title { ("", r#"<p:ph type="title"/>"#) } else { (r#" txBox="1""#, "") };
    format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{} {id}"/><p:cNvSpPr{is_box}/><p:nvPr>{kind}</p:nvPr></p:nvSpPr><p:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="square" lIns="0" tIns="0" rIns="0" bIns="0" anchor="t"><a:noAutofit/></a:bodyPr><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#,
        // PowerPoint measures letters a little wider, so a text that fits exactly would break.
        if t.is_title { "Title" } else { "Text" }, place(t.left, t.top, t.wide + 5.0, t.tall()))
}

fn table_shape(t: &Table, id: usize) -> String {
    let grid: String = t.wides.iter().map(|w| format!(r#"<a:gridCol w="{}"/>"#, emu(*w))).collect();
    let plain = ["L", "R", "T", "B"].map(|s| format!(r#"<a:ln{s} w="0"><a:noFill/></a:ln{s}>"#)).concat();
    let rows: String = t.rows.iter().zip(&t.talls).enumerate().map(|(n, (row, tall))| {
        let cells: String = row.iter().enumerate().map(|(c, cell)| {
            let (x, y, side) = (emu(t.size * 0.6), emu(t.size * 0.45), if is_right(t, c) { "r" } else { "l" });
            let text = if cell.is_empty() { format!(r#"<a:endParaRPr lang="en-US" sz="{}"/>"#, (t.size * 100.0).round()) } else { run(cell, t.size, n == 0, row_ink(n, t)) };
            format!(r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr algn="{side}"/>{text}</a:p></a:txBody><a:tcPr marL="{x}" marR="{x}" marT="{y}" marB="{y}">{plain}{}</a:tcPr></a:tc>"#, fill(row_color(n, t)))
        }).collect();
        format!(r#"<a:tr h="{}">{cells}</a:tr>"#, emu(*tall))
    }).collect();
    format!(r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Table {id}"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm>{}</p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>{grid}</a:tblGrid>{rows}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#, place(t.left, t.top, t.wides.iter().sum(), t.talls.iter().sum()))
}

fn shape(shape: &Shape, id: usize) -> String {
    match shape {
        Shape::Text(t) => text_shape(t, id),
        Shape::Table(t) => table_shape(t, id),
        Shape::Box { left, top, wide, tall, color } => format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Box {id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{}<a:ln><a:noFill/></a:ln></p:spPr></p:sp>"#, place(*left, *top, *wide, *tall), fill(color)),
        Shape::Logo { left, top, wide, tall } => format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Logo" descr="Logo"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#, place(*left, *top, *wide, *tall)),
    }
}

fn links(all: &[(&str, String)]) -> String {
    let all: String = all.iter().enumerate().map(|(n, (kind, target))| format!(r#"<Relationship Id="rId{}" Type="{KIND}/{kind}" Target="{target}"/>"#, n + 1)).collect();
    format!(r#"{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{all}</Relationships>"#)
}

fn theme(color: &str) -> String {
    let fonts = r#"<a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    let one = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let line = format!(r#"<a:ln w="9525">{one}</a:ln>"#);
    let accents: String = [color, "#626a78", "#0aac23", "#fbb315", "#dc3c3d", "#7c5cd6"].iter().enumerate().map(|(n, c)| format!(r#"<a:accent{0}><a:srgbClr val="{1}"/></a:accent{0}>"#, n + 1, hex(c))).collect();
    format!(r#"{HEAD}<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Slides"><a:themeElements><a:clrScheme name="Slides"><a:dk1><a:srgbClr val="1B1F27"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="626A78"/></a:dk2><a:lt2><a:srgbClr val="EEF0F4"/></a:lt2>{accents}<a:hlink><a:srgbClr val="{0}"/></a:hlink><a:folHlink><a:srgbClr val="626A78"/></a:folHlink></a:clrScheme><a:fontScheme name="Slides"><a:majorFont>{fonts}</a:majorFont><a:minorFont>{fonts}</a:minorFont></a:fontScheme><a:fmtScheme name="Slides"><a:fillStyleLst>{one}{one}{one}</a:fillStyleLst><a:lnStyleLst>{line}{line}{line}</a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst>{one}{one}{one}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#, hex(color))
}

const BACK: &str = r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>"#;

fn holder(kind: &str, id: usize, at: &str, text: &str) -> String {
    format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{kind} {id}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {kind}/></p:nvPr></p:nvSpPr><p:spPr>{at}</p:spPr>{text}</p:sp>"#).replace(&format!("name=\"{kind} {id}\""), &format!("name=\"Placeholder {id}\""))
}

/// A PowerPoint file in which every text and table can be changed.
pub fn pptx(slides: &[Slide], look: &Look, logo: Option<&[u8]>) -> Done<Vec<u8>> {
    let failed = |e: String| format!("The file can't be written: {e}");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |name: &str, bytes: &[u8]| zip.start_file(name, SimpleFileOptions::default()).map_err(|e| failed(e.to_string())).and_then(|()| zip.write_all(bytes).map_err(|e| failed(e.to_string())));
    let count = slides.len();
    let kinds: String = [("ppt/presentation.xml", "presentation.main"), ("ppt/slideMasters/slideMaster1.xml", "slideMaster"), ("ppt/slideLayouts/slideLayout1.xml", "slideLayout"), ("ppt/notesMasters/notesMaster1.xml", "notesMaster")].map(|(n, k)| (n.to_owned(), k)).into_iter()
        .chain((1..=count).flat_map(|n| [(format!("ppt/slides/slide{n}.xml"), "slide"), (format!("ppt/notesSlides/notesSlide{n}.xml"), "notesSlide")]))
        .map(|(n, k)| format!(r#"<Override PartName="/{n}" ContentType="application/vnd.openxmlformats-officedocument.presentationml.{k}+xml"/>"#)).collect();
    let themes = [1, 2].map(|n| format!(r#"<Override PartName="/ppt/theme/theme{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#)).concat();
    put("[Content_Types].xml", format!(r#"{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="jpeg" ContentType="image/jpeg"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{kinds}{themes}</Types>"#).as_bytes())?;
    put("_rels/.rels", links(&[("officeDocument", "ppt/presentation.xml".into())]).as_bytes())?;
    let ids: String = (0..count).map(|n| format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 256 + n, n + 4)).collect();
    put("ppt/presentation.xml", format!(r#"{HEAD}<p:presentation {NAMES} saveSubsetFonts="1"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id="rId2"/></p:notesMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="{}" cy="{}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#, emu(WIDTH), emu(HEIGHT)).as_bytes())?;
    let mut parts = vec![("slideMaster", "slideMasters/slideMaster1.xml".to_owned()), ("notesMaster", "notesMasters/notesMaster1.xml".into()), ("theme", "theme/theme1.xml".into())];
    parts.extend((1..=count).map(|n| ("slide", format!("slides/slide{n}.xml"))));
    put("ppt/_rels/presentation.xml.rels", links(&parts).as_bytes())?;
    for n in [1, 2] { put(&format!("ppt/theme/theme{n}.xml"), theme(&look.color).as_bytes())?; }

    let title_at = format!("<a:xfrm>{}</a:xfrm>", place(56.0, 40.0, WIDTH - 112.0, 82.0));
    let title = holder(r#"type="title""#, 2, &title_at, r#"<p:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0" anchor="t"/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Title</a:t></a:r></a:p></p:txBody>"#);
    let styles = r#"<p:txStyles><p:titleStyle><a:lvl1pPr algn="l"><a:buNone/><a:defRPr sz="3200" b="1"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mj-lt"/></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr algn="l"><a:defRPr sz="2400"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/></a:defRPr></a:lvl1pPr></p:bodyStyle><p:otherStyle><a:lvl1pPr algn="l"><a:defRPr sz="1800"/></a:lvl1pPr></p:otherStyle></p:txStyles>"#;
    put("ppt/slideMasters/slideMaster1.xml", format!(r#"{HEAD}<p:sldMaster {NAMES}><p:cSld>{BACK}<p:spTree>{TREE}{title}</p:spTree></p:cSld>{COLORS}<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>{styles}</p:sldMaster>"#).as_bytes())?;
    put("ppt/slideMasters/_rels/slideMaster1.xml.rels", links(&[("slideLayout", "../slideLayouts/slideLayout1.xml".into()), ("theme", "../theme/theme1.xml".into())]).as_bytes())?;
    put("ppt/slideLayouts/slideLayout1.xml", format!(r#"{HEAD}<p:sldLayout {NAMES} type="titleOnly" preserve="1"><p:cSld name="Title only"><p:spTree>{TREE}{title}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#).as_bytes())?;
    put("ppt/slideLayouts/_rels/slideLayout1.xml.rels", links(&[("slideMaster", "../slideMasters/slideMaster1.xml".into())]).as_bytes())?;

    let (picture, body) = (r#"<a:xfrm><a:off x="685800" y="1143000"/><a:ext cx="5486400" cy="3086100"/></a:xfrm>"#, r#"<a:xfrm><a:off x="685800" y="4400550"/><a:ext cx="5486400" cy="3600450"/></a:xfrm>"#);
    let empty = r#"<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody>"#;
    let image = |at: &str| holder(r#"type="sldImg""#, 2, at, "").replace("<a:spLocks noGrp=\"1\"/>", "<a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/>");
    let frame = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
    put("ppt/notesMasters/notesMaster1.xml", format!(r#"{HEAD}<p:notesMaster {NAMES}><p:cSld>{BACK}<p:spTree>{TREE}{}{}</p:spTree></p:cSld>{COLORS}<p:notesStyle><a:lvl1pPr algn="l"><a:defRPr sz="1200"/></a:lvl1pPr></p:notesStyle></p:notesMaster>"#, image(&format!("{picture}{frame}")), holder(r#"type="body" idx="1""#, 3, &format!("{body}{frame}"), empty).replace("name=\"type=\"body\" idx=\"1\" 3\"", "name=\"Notes\"")).as_bytes())?;
    put("ppt/notesMasters/_rels/notesMaster1.xml.rels", links(&[("theme", "../theme/theme2.xml".into())]).as_bytes())?;
    if let Some(logo) = logo { put("ppt/media/logo.jpeg", logo)?; }

    for (n, slide) in slides.iter().enumerate() {
        let n = n + 1;
        let shapes: String = draw(slide, look, n).shapes.iter().filter(|s| logo.is_some() || !matches!(s, Shape::Logo { .. })).enumerate().map(|(i, s)| shape(s, i + 2)).collect();
        put(&format!("ppt/slides/slide{n}.xml"), format!(r#"{HEAD}<p:sld {NAMES}><p:cSld><p:spTree>{TREE}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#).as_bytes())?;
        let mut parts = vec![("slideLayout", "../slideLayouts/slideLayout1.xml".to_owned())];
        if logo.is_some() { parts.push(("image", "../media/logo.jpeg".into())); }
        parts.push(("notesSlide", format!("../notesSlides/notesSlide{n}.xml")));
        put(&format!("ppt/slides/_rels/slide{n}.xml.rels"), links(&parts).as_bytes())?;
        let notes: String = slide.notes.lines().map(|l| format!(r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{}</a:t></a:r></a:p>"#, safe(l))).collect();
        let notes = if notes.is_empty() { empty.to_owned() } else { format!("<p:txBody><a:bodyPr/><a:lstStyle/>{notes}</p:txBody>") };
        put(&format!("ppt/notesSlides/notesSlide{n}.xml"), format!(r#"{HEAD}<p:notes {NAMES}><p:cSld><p:spTree>{TREE}{}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#, image(""), holder(r#"type="body" idx="1""#, 3, "", &notes)).as_bytes())?;
        put(&format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"), links(&[("notesMaster", "../notesMasters/notesMaster1.xml".into()), ("slide", format!("../slides/slide{n}.xml"))]).as_bytes())?;
    }
    zip.finish().map(Cursor::into_inner).map_err(|e| failed(e.to_string()))
}

/// The same slides as a PDF, with the letters every PDF reader has.
pub fn pdf(slides: &[Slide], look: &Look, logo: Option<&[u8]>) -> Done<Vec<u8>> {
    let texts: Vec<&str> = slides.iter().flat_map(|s| [&s.title, &s.text, &s.more]).chain([&look.foot]).map(String::as_str).collect();
    let strange = unsupported(&texts);
    if !strange.is_empty() { return Err(format!("A PDF can't show these letters here: {strange}. Download the PowerPoint file and save it as PDF there")) }
    let mut file = Pdf::new();
    let (catalog, tree, regular, bold, picture) = (Ref::new(1), Ref::new(2), Ref::new(3), Ref::new(4), Ref::new(5));
    let page = |n: usize| (Ref::new(6 + n as i32 * 2), Ref::new(7 + n as i32 * 2));
    file.catalog(catalog).pages(tree);
    file.pages(tree).kids((0..slides.len()).map(|n| page(n).0)).count(slides.len() as i32);
    for (id, name) in [(regular, &b"Helvetica"[..]), (bold, b"Helvetica-Bold")] { file.type1_font(id).base_font(Name(name)).encoding_predefined(Name(b"WinAnsiEncoding")); }
    if let (Some(bytes), Some((w, h))) = (logo, look.logo) {
        let mut image = file.image_xobject(picture, bytes);
        image.filter(Filter::DctDecode);
        image.width(w as i32).height(h as i32).bits_per_component(8);
        image.color_space().device_rgb();
        image.finish();
    }
    for (n, slide) in slides.iter().enumerate() {
        let (id, content) = page(n);
        let mut at = file.page(id);
        at.media_box(Rect::new(0.0, 0.0, WIDTH, HEIGHT)).parent(tree).contents(content);
        let mut means = at.resources();
        means.fonts().pair(Name(b"Regular"), regular).pair(Name(b"Bold"), bold);
        if logo.is_some() { means.x_objects().pair(Name(b"Logo"), picture); }
        means.finish();
        at.finish();
        let mut out = Content::new();
        for shape in flat(&draw(slide, look, n + 1).shapes) {
            match &shape {
                Shape::Box { left, top, wide, tall, color } => { let [r, g, b] = rgb(color); out.set_fill_rgb(r, g, b).rect(*left, HEIGHT - top - tall, *wide, *tall).fill_nonzero(); }
                Shape::Logo { left, top, wide, tall } if logo.is_some() => { out.save_state().transform([*wide, 0.0, 0.0, *tall, *left, HEIGHT - top - tall]).x_object(Name(b"Logo")).restore_state(); }
                Shape::Text(t) => for (down, has_point, line) in t.lines() {
                    let base = HEIGHT - (t.top + down + t.size * 0.95);
                    let mut write = |x: f32, color: &str, text: &str| {
                        let [r, g, b] = rgb(color);
                        out.set_fill_rgb(r, g, b).begin_text().set_font(Name(if t.bold { b"Bold" } else { b"Regular" }), t.size).next_line(x, base).show(Str(&WINDOWS_1252.encode(text).0)).end_text();
                    };
                    if let Some(color) = t.points.as_deref().filter(|_| has_point) { write(t.left + t.size * 0.13, color, "•"); }
                    let long = width(&line, t.size, t.bold);
                    write(match t.side { Side::Left => t.left + t.indent(), Side::Right => t.left + t.wide - long }, &t.color, &line);
                },
                _ => {}
            }
        }
        file.stream(content, &out.finish());
    }
    Ok(file.finish())
}
