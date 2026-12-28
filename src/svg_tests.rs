use super::*;

/// A picture of 16 × 8 pixels, red on the left and blue on the right.
pub const JPEG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAAIABADASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAf/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFAEBAAAAAAAAAAAAAAAAAAAAB//EABkRAAIDAQAAAAAAAAAAAAAAAAAHRIPDRf/aAAwDAQACEQMRAD8AgSUgS0x0KtBfbUGzM//Z";
pub const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAICAIAAAB/FOjAAAAAHElEQVR42mM8ISfHgA2EMazCKs7EQCIY1UAMAAAIYwIU/apQaQAAAABJRU5ErkJggg==";

pub fn svg(size: (u32, u32), inside: &str) -> String {
    let (w, h) = size;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         width=\"{w}\" height=\"{h}\">{inside}</svg>"
    )
}

fn drawing(text: &str) -> Drawing {
    match Drawing::new(text) {
        Ok(drawing) => drawing,
        Err(problem) => panic!("{problem}: {text}"),
    }
}

/// Draws the whole picture at `scale` pixels for each CSS pixel.
fn draw(drawing: &Drawing, scale: f32) -> ((u32, u32), Vec<u8>) {
    let (w, h) = drawing.size;
    let grid = ((w * scale).round() as u32, (h * scale).round() as u32);
    let rgba = drawing.draw(grid, [0, 0, grid.0, grid.1]).unwrap();
    save(grid, &rgba);
    (grid, rgba)
}

/// Writes the pictures to the folder in `NUNJARI_PICTURES`, to look at them.
fn save((w, h): (u32, u32), rgba: &[u8]) {
    let Some(folder) = std::env::var_os("NUNJARI_PICTURES") else {
        return;
    };
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("picture").replace("::", ".");
    let png = rune::encode_png_rgba8(w, h, rgba).unwrap();
    let mut file = std::path::Path::new(&folder).join(format!("{name}.png"));
    let mut n = 1;
    while file.exists() {
        n += 1;
        file.set_file_name(format!("{name}-{n}.png"));
    }
    std::fs::write(file, png).unwrap();
}

/// How many pixels of an area are at least half opaque.
fn ink((grid, rgba): &((u32, u32), Vec<u8>), [x, y, w, h]: [u32; 4]) -> usize {
    let row = |y: u32| (x..x + w).map(move |x| (y * grid.0 + x) as usize * 4 + 3);
    (y..y + h).flat_map(row).filter(|&a| rgba[a] >= 128).count()
}

fn colour((grid, rgba): &((u32, u32), Vec<u8>), x: u32, y: u32) -> [u8; 4] {
    let at = (y * grid.0 + x) as usize * 4;
    rgba[at..at + 4].try_into().unwrap()
}

/// The file as the renderer gets it.
fn prepared(text: &str) -> String {
    prepare(text, &Scan::new(text)).0.unwrap()
}

#[test]
fn a_file_without_text_stays_as_it_is() {
    let file = svg((10, 10), "<path d=\"M0 0H5V5Z\"/><title>가</title>");
    let scan = Scan::new(&file);
    assert!(prepare(&file, &scan).0.is_none());
    let drawing = drawing(&file);
    assert_eq!(drawing.size, (10.0, 10.0));
    assert_eq!(drawing.lacks, Lacks::default());
}

#[test]
fn the_font_shorthand_is_split() {
    let font = shorthand("italic 700 12px/1.5 'A B', serif").unwrap();
    assert_eq!((font.style, font.weight.as_str()), ("italic", "700"));
    assert_eq!(
        (font.size.as_str(), font.family.as_str()),
        ("12px", "'A B', serif")
    );
    let font = shorthand("normal small-caps 1.2em / 2 x").unwrap();
    assert_eq!((font.size.as_str(), font.family.as_str()), ("1.2em", "x"));
    assert_eq!(shorthand("inherit"), None);
    assert_eq!(shorthand("12px"), None);

    // Matplotlib with `svg.fonttype` set to `none`. The font that it asks for is not installed.
    let file = svg(
        (200, 80),
        "<text style=\"font: 40px 'No Such Font', sans-serif; text-anchor: middle\" \
         transform=\"translate(100 60)\">0.5</text>",
    );
    let text = prepared(&file);
    let new = "font-style:normal;font-weight:normal;font-size:40px;font-family:Arial; text-anchor";
    assert!(text.contains(new), "{text}");
    let picture = draw(&drawing(&file), 1.0);
    // The digits are as high as the size of the font asks for, and in the middle.
    let rows = (0..80)
        .filter(|&y| ink(&picture, [0, y, 200, 1]) > 0)
        .count();
    assert!((27..=31).contains(&rows), "{rows}");
    let (left, right) = (
        ink(&picture, [0, 0, 100, 80]),
        ink(&picture, [100, 0, 100, 80]),
    );
    assert!(left > 100 && right > 100, "{left} {right}");
}

#[test]
fn letters_get_a_font_that_has_them() {
    let text = |inside: &str| prepared(&svg((300, 50), inside));
    // A font without Hangul.
    let new = text("<text font-family=\"Arial\">처리 시간 (s)</text>");
    let expected = "<text font-family=\"Arial\">\
        <tspan style=\"font-family:Malgun Gothic\">처리 시간 (s)</tspan></text>";
    assert!(new.contains(expected), "{new}");
    // The font of the file has all letters.
    for same in [
        "<text font-family=\"Arial\">time (s)</text>",
        "<text font-family=\"Batang\">시간</text>",
        "<g font-family=\"Batang\"><text>시간</text></g>",
    ] {
        assert!(text(same).contains(same), "{same}");
    }
    // No font has all letters of this text.
    let new = text("<text font-family=\"Arial\">가 \u{12000}</text>");
    let expected = "<tspan style=\"font-family:Malgun Gothic\">가 </tspan>\
        <tspan style=\"font-family:Segoe UI Historic\">\u{12000}</tspan>";
    assert!(new.contains(expected), "{new}");
    // It is unknown which text has the font of the style sheet.
    let new = text("<style>.a{font-family:Consolas,serif}</style><text class=\"a\">가</text>");
    assert!(new.contains(".a{font-family:Consolas}"), "{new}");
    assert!(
        new.contains("<tspan style=\"font-family:Malgun Gothic\">가</tspan>"),
        "{new}"
    );
}

#[test]
fn letters_that_no_font_has_are_reported() {
    // The script Mro, and a code point without a character.
    let file = svg(
        (100, 50),
        "<text y=\"40\">a\u{16a40}b\u{16a40}&#x378;</text>",
    );
    let drawing = drawing(&file);
    let letters: Vec<char> = drawing.lacks.letters.iter().copied().collect();
    assert_eq!(letters, ['\u{378}', '\u{16a40}']);
}

#[test]
fn text_of_all_kinds_is_drawn() {
    // One line for each kind, 40 pixels high.
    let lines = [
        ("Arial, sans-serif", "Makespan (min)"),
        ("Arial, sans-serif", "작업 완료 시간"),
        ("Times, serif", "αβγδ ΔΣΩ μ σ²"),
        ("sans-serif", "≤ ≥ ≠ ± × ∑ ∫ √ ∞ ∈ ∀ →"),
        ("monospace", "0123456789 −1.5e3"),
        ("'No Such Font'", "&#xac00;&amp;나 ℝ ℕ 𝑥"),
    ];
    let mut inside = String::new();
    for (i, (font, text)) in lines.iter().enumerate() {
        let y = i * 40 + 30;
        inside += &format!(
            "<text x=\"10\" y=\"{y}\" font-size=\"24\" font-family=\"{font}\">{text}</text>"
        );
    }
    let drawing = drawing(&svg((400, 240), &inside));
    assert_eq!(drawing.lacks, Lacks::default());
    let picture = draw(&drawing, 2.0);
    for (i, line) in lines.iter().enumerate() {
        let ink = ink(&picture, [0, i as u32 * 80, 800, 80]);
        assert!(ink > 1000, "{line:?}: {ink}");
    }
}

#[test]
fn a_turned_title_is_drawn_upwards() {
    let file = svg(
        (60, 200),
        "<text transform=\"rotate(-90)\" x=\"-190\" y=\"40\" font-size=\"30\">완료 시각</text>",
    );
    let picture = draw(&drawing(&file), 1.0);
    let columns = (0..60)
        .filter(|&x| ink(&picture, [x, 0, 1, 200]) > 0)
        .count();
    let rows = (0..200)
        .filter(|&y| ink(&picture, [0, y, 60, 1]) > 0)
        .count();
    assert!(columns < 35 && rows > 80, "{columns} × {rows}");
    // It starts at the bottom.
    assert!(ink(&picture, [0, 150, 60, 50]) > 50);
}

#[test]
fn letters_are_put_where_the_lists_say() {
    let inside = "<text font-size=\"20\"><tspan x=\"10 60 110\" y=\"30\">abc</tspan>\
        <tspan x=\"10,60\" y=\"60 70\">가나다</tspan></text>";
    let file = svg((150, 100), inside);
    let text = prepared(&file);
    let expected = "<tspan x=\"10 60 110\" y=\"30\"><tspan x=\"10\">a</tspan>\
        <tspan x=\"60\">b</tspan><tspan x=\"110\">c</tspan></tspan>";
    assert!(text.contains(expected), "{text}");
    let expected = "<tspan x=\"60\" y=\"70\" style=\"font-family:Malgun Gothic\">나</tspan>\
        <tspan style=\"font-family:Malgun Gothic\">다</tspan>";
    assert!(text.contains(expected), "{text}");
    let picture = draw(&drawing(&file), 1.0);
    for x in [5, 55, 105] {
        assert!(ink(&picture, [x, 10, 30, 25]) > 20, "{x}");
    }
    assert_eq!(ink(&picture, [30, 10, 25, 25]), 0);
}

/// How far the edge of a black shape is from `(x, y)` in the direction of `angle` degrees.
fn reach(picture: &((u32, u32), Vec<u8>), (x, y): (f32, f32), angle: f32) -> f32 {
    let (sin, cos) = angle.to_radians().sin_cos();
    let is_black = |r: f32| colour(picture, (x + r * cos) as u32, (y + r * sin) as u32)[3] >= 128;
    let steps = (0..).map(|n| n as f32 * 0.1);
    steps.take_while(|&r| is_black(r)).last().unwrap_or(0.0)
}

#[test]
fn small_circles_are_round_when_they_are_enlarged() {
    let inside = "<g fill=\"#000\"><circle cx=\"5\" cy=\"5\" r=\"3\"><title>a</title></circle>\
        <ellipse cx=\"15px\" cy=\"5\" rx=\"3\" ry=\"4\"/>\
        <rect x=\"22\" y=\"2\" width=\"6\" height=\"6\" rx=\"3\"/>\
        <rect x=\"32\" y=\"2\" width=\"6\" height=\"6\" ry=\"3\" rx=\"3\"/></g>";
    let file = svg((40, 10), inside);
    let text = prepared(&file);
    assert!(text.contains("<title>a</title></path>"), "{text}");
    let picture = draw(&drawing(&file), 40.0);
    for (x, a, b) in [
        (5.0, 3.0, 3.0),
        (15.0, 3.0, 4.0),
        (25.0, 3.0, 3.0),
        (35.0, 3.0, 3.0),
    ] {
        for angle in [0.0, 20.0, 45.0, 70.0, 90.0, 135.0, 225.0, 300.0f32] {
            let (sin, cos) = angle.to_radians().sin_cos();
            let expected = 40.0 * a * b / (b * cos).hypot(a * sin);
            let found = reach(&picture, (x * 40.0, 200.0), angle);
            assert!(
                (found - expected).abs() < 1.0,
                "{x} {angle}: {found} {expected}"
            );
        }
    }
    // A style sheet finds the element by its name, and the renderer knows other units.
    for same in [
        svg(
            (10, 10),
            "<style>g circle{fill:red}</style><circle r=\"3\"/>",
        ),
        svg((10, 10), "<circle cx=\"50%\" r=\"3\"/>"),
        svg((10, 10), "<circle r=\"0\"/><rect rx=\"1em\"/>"),
    ] {
        assert_eq!(prepared(&same), same);
    }
    let prefixed = "<s:svg xmlns:s=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\
        <s:circle r=\"9\"></s:circle></s:svg>";
    assert!(prepared(prefixed).contains("</s:path></s:svg>"));
    assert_eq!(colour(&draw(&drawing(prefixed), 1.0), 1, 1), [0, 0, 0, 255]);
}

#[test]
fn shapes_colours_and_pictures_are_drawn() {
    let inside = format!(
        "<defs><linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"#f00\"/>\
         <stop offset=\"1\" stop-color=\"#00f\"/></linearGradient>\
         <clipPath id=\"c\"><rect x=\"0\" y=\"40\" width=\"10\" height=\"20\"/></clipPath></defs>\
         <rect width=\"100\" height=\"20\" fill=\"url(#g)\"/>\
         <rect y=\"20\" width=\"100\" height=\"20\" fill=\"#0f0\" fill-opacity=\"0.5\"/>\
         <rect y=\"40\" width=\"100\" height=\"20\" clip-path=\"url(#c)\"/>\
         <image y=\"60\" width=\"32\" height=\"16\" href=\"data:image/png;base64,{PNG}\"/>\
         <image x=\"50\" y=\"60\" width=\"32\" height=\"16\" \
         xlink:href=\"data:image/jpeg;base64,{JPEG}\"/>"
    );
    let drawing = drawing(&svg((100, 80), &inside));
    assert_eq!(drawing.lacks, Lacks::default());
    let picture = draw(&drawing, 1.0);
    let [r, _, b, a] = colour(&picture, 2, 10);
    assert!(r > 230 && b < 30 && a == 255);
    let [r, _, b, _] = colour(&picture, 97, 10);
    assert!(r < 30 && b > 230);
    let [_, g, _, a] = colour(&picture, 50, 30);
    assert!(g == 255 && (126..=129).contains(&a), "{a}");
    assert_eq!(colour(&picture, 5, 50), [0, 0, 0, 255]);
    assert_eq!(colour(&picture, 20, 50)[3], 0);
    for x in [4, 54] {
        let ([r, _, b, _], [r2, _, b2, _]) =
            (colour(&picture, x, 68), colour(&picture, x + 20, 68));
        assert!(
            r > 150 && b < 90 && r2 < 90 && b2 > 150,
            "{x}: {r} {b} {r2} {b2}"
        );
    }
}

/// The size on screen differs from the units inside.
#[test]
fn parts_are_the_same_as_the_whole() {
    let marks: String = (0..20)
        .map(|i| {
            let (x, y) = (i * 9 + 5, i * 4 + 6);
            format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"3.3\"/><text x=\"{x}\" y=\"{y}\" font-size=\"7\">가{i}</text>")
        })
        .collect();
    let paint = "<defs><linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"200\">\
        <stop offset=\"0\" stop-color=\"#fcc\"/><stop offset=\"1\" stop-color=\"#ccf\"/></linearGradient></defs>\
        <rect width=\"100%\" height=\"100%\" fill=\"url(#g)\"/>";
    for (root, size) in [
        ("width=\"200\" height=\"100\"", (200.0, 100.0)),
        ("viewBox=\"0 0 200 100\"", (200.0, 100.0)),
        (
            "width=\"301pt\" height=\"151pt\" viewBox=\"-10 -5 220 110\"",
            (401.33, 201.33),
        ),
        (
            "width=\"300\" height=\"300\" viewBox=\"0 0 200 100\" preserveAspectRatio=\"xMinYMax\"",
            (300.0, 300.0),
        ),
        (
            "width=\"100\" height=\"300\" viewBox=\"0 0 200 100\" preserveAspectRatio=\"none\"",
            (100.0, 300.0),
        ),
        (
            "width=\"100\" height=\"100\" viewBox=\"0 0 200 100\" preserveAspectRatio=\"xMidYMid slice\"",
            (100.0, 100.0),
        ),
    ] {
        let file = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {root}>{paint}{marks}</svg>");
        let drawing = drawing(&file);
        assert!(drawing.has_parts);
        let (w, h) = drawing.size;
        assert!(
            (w - size.0).abs() < 0.1 && (h - size.1).abs() < 0.1,
            "{root}: {w} × {h}"
        );
        let (grid, whole) = draw(&drawing, 2.37);
        let part = [grid.0 / 3, grid.1 / 4, grid.0 / 2, grid.1 / 2];
        let rgba = drawing.draw(grid, part).unwrap();
        save((part[2], part[3]), &rgba);
        let mut most = 0;
        let mut sum = 0u64;
        for y in 0..part[3] {
            for x in 0..part[2] * 4 {
                let a = whole[(((part[1] + y) * grid.0 + part[0]) * 4 + x) as usize];
                let b = rgba[(y * part[2] * 4 + x) as usize];
                most = most.max(a.abs_diff(b));
                sum += u64::from(a.abs_diff(b));
            }
        }
        let mean = sum as f64 / rgba.len() as f64;
        assert!(mean < 0.5, "{root}: {mean:.3}, at most {most}");
    }
}

/// At the largest zoom a picture has more pixels on each side than the renderer accepts for one
/// drawing, and shapes reach far beyond the part.
#[test]
fn a_part_is_exact_at_a_large_zoom() {
    let marks = "<path d=\"M0 0L800 600\" stroke=\"#000\" stroke-width=\"0.5\"/>\
        <path d=\"M0 0H800V600H0Z\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.25\"/>\
        <circle cx=\"400\" cy=\"100\" r=\"1\"/><text x=\"700\" y=\"100\" font-size=\"2\">가</text>";
    let drawing = drawing(&svg((800, 600), marks));
    let zoom = 48;
    let grid = (800 * zoom, 600 * zoom);
    let part = |x: u32, y: u32| {
        let rgba = drawing.draw(grid, [x, y, 400, 300]).unwrap();
        save((400, 300), &rgba);
        ((400, 300), rgba)
    };
    // The diagonal goes through opposite corners of each of these parts.
    for i in [0, 10, 48, 95] {
        let part = part(i * 400, i * 300);
        for x in (20..380).step_by(40) {
            assert_eq!(colour(&part, x, x * 3 / 4)[3], 255, "{i} {x}");
        }
        assert_eq!(colour(&part, 300, 100)[3], 0, "{i}");
    }
    // The outline is 12 pixels wide, and one half of it is inside.
    let end = part(grid.0 - 400, grid.1 - 700);
    assert_eq!(ink(&end, [0, 0, 400, 1]), 6);
    let circle = part(400 * zoom - 200, 100 * zoom - 150);
    for angle in [0.0, 30.0, 45.0, 60.0, 90.0, 200.0] {
        let found = reach(&circle, (200.0, 150.0), angle);
        assert!((found - 48.0).abs() < 1.0, "{angle}: {found}");
    }
    assert!(ink(&part(700 * zoom, 98 * zoom), [0, 0, 200, 200]) > 500);
}

#[test]
fn a_gradient_that_depends_on_the_size_is_drawn_whole() {
    let gradient = |attributes: &str| {
        let inside = format!("<linearGradient id=\"g\" {attributes}/><rect fill=\"url(#g)\"/>");
        drawing(&svg((10, 10), &inside)).has_parts
    };
    assert!(gradient("x1=\"0%\" x2=\"50%\""));
    assert!(gradient("gradientUnits=\"userSpaceOnUse\" x2=\"5\""));
    assert!(!gradient("gradientUnits=\"userSpaceOnUse\" x2=\"50%\""));
    assert!(!gradient("gradientUnits=\"userSpaceOnUse\""));
}

#[test]
fn what_is_not_drawn_is_reported() {
    let of = |inside: &str| drawing(&svg((100, 50), inside)).lacks;
    let files = |files| Lacks {
        files,
        ..Lacks::default()
    };
    for link in [
        "http://example.com/a.png",
        "a.png",
        "file:///C:/a.png",
        r"\\server\a.png",
    ] {
        assert_eq!(of(&format!("<image href=\"{link}\"/>")), files(1), "{link}");
    }
    assert_eq!(
        of("<use xlink:href=\"b.svg#a\"/><style>@import 'a.css';</style>"),
        files(2)
    );
    assert_eq!(of("<g id=\"a\"/><use href=\"#a\"/>"), Lacks::default());
    let broken = "<image href=\"data:image/avif;base64,AAAA\"/>";
    assert_eq!(of(broken).images, 1);
    let start = &PNG[..PNG.len() / 8 * 4];
    let broken = format!("<image href=\"data:image/png;base64,{start}\"/>");
    assert_eq!(of(&broken).images, 1);
    assert!(of("<script>document.title = '가';</script>").scripts);
    assert!(of("<rect><animate attributeName=\"x\" to=\"5\"/></rect>").animated);
    assert!(of("<style>@font-face{font-family:x;src:url(data:,)}</style>").fonts);
    assert!(of("<text><textPath href=\"#a\">a</textPath></text>").curved);
    let html = "<foreignObject width=\"90\" height=\"40\">\
        <div xmlns=\"http://www.w3.org/1999/xhtml\">노드 a</div></foreignObject>";
    let lacks = of(html);
    assert!(lacks.html && lacks.letters.is_empty());
    // draw.io writes the same text again for programs without HTML.
    let both = format!("<switch>{html}<text x=\"50\" y=\"30\">노드</text></switch>");
    assert_eq!(of(&both), Lacks::default());
    assert!(!prepared(&svg((100, 50), &both)).contains("foreignObject"));
}

#[test]
fn variables_have_their_values() {
    let file = svg(
        (100, 50),
        "<style>:root{--main:#0000ff;--all:var(--main)} .a{fill:var(--all)}\
         @media (prefers-color-scheme: dark){:root{--main:#ffffff}}</style>\
         <rect class=\"a\" width=\"20\" height=\"50\"/>\
         <rect x=\"20\" width=\"20\" height=\"50\" fill=\"var(--no, rgb(255, 0, 0))\"/>\
         <g style=\"--near:#00ff00\"><rect x=\"40\" width=\"20\" height=\"50\" fill=\"var(--near)\"/></g>\
         <rect x=\"60\" width=\"20\" height=\"50\" style=\"fill:light-dark(var(--main), #fff)\"/>",
    );
    let drawing = drawing(&file);
    assert_eq!(drawing.lacks, Lacks::default());
    let picture = draw(&drawing, 1.0);
    let (blue, red, green) = ([0, 0, 255, 255], [255, 0, 0, 255], [0, 255, 0, 255]);
    let colours = [10, 30, 50, 70].map(|x| colour(&picture, x, 25));
    assert_eq!(colours, [blue, red, green, blue]);
}

#[test]
fn variables_that_depend_on_the_place_are_reported() {
    let names = |css: &str, inside: &str| {
        let (text, names) = css::resolve(&svg((9, 9), &format!("<style>{css}</style>{inside}")));
        let has_changed = text.is_some();
        (has_changed, names.into_iter().collect::<Vec<_>>())
    };
    let two = ".a{--c:red} .b{--c:blue} rect{fill:var(--c)}";
    assert_eq!(names(two, ""), (true, vec!["var()"]));
    let inside = "<rect class=\"a\" style=\"--c:red\"/>";
    assert_eq!(names(".a{fill:var(--c)}", inside), (true, vec!["var()"]));
    assert_eq!(names(".a{fill:red}", inside), (false, vec![]));
    let wide = "@media (min-width: 9px){.a{fill:red}}";
    assert_eq!(names(wide, ""), (true, vec!["@media"]));
    assert_eq!(names("@media print{.a{fill:red}}", ""), (true, vec![]));

    // Each variable has the previous one many times.
    let many = |i: usize| format!("--v{}:{};", i + 1, format!("var(--v{i}) ").repeat(99));
    let bomb: String = (0..9).map(many).collect();
    let css = format!(":root{{--v0:1;{bomb}}} .a{{x:var(--v9)}}");
    let (text, _) = css::resolve(&svg((9, 9), &format!("<style>{css}</style>")));
    assert!(text.unwrap().len() < 64 << 20);
    for part in 0..css.len() {
        css::resolve(&svg((9, 9), &format!("<style>{}</style>", &css[..part])));
        if part > 300 {
            break;
        }
    }
}

#[test]
fn the_colour_behind_the_picture_is_drawn() {
    let of = |root: &str, inside: &str| {
        let name = "http://www.w3.org/2000/svg";
        let file =
            format!("<svg xmlns=\"{name}\" width=\"40\" height=\"20\" {root}>{inside}</svg>");
        let drawing = drawing(&file);
        let names: Vec<_> = drawing.lacks.names.iter().copied().collect();
        (colour(&draw(&drawing, 1.0), 30, 10), names)
    };
    let half = "<rect x=\"20\" width=\"20\" height=\"20\" fill=\"#f00\" opacity=\"0.5\"/>";
    let dark = "style=\"background-color: #102030\"";
    assert_eq!(of(dark, ""), ([0x10, 0x20, 0x30, 255], vec![]));
    let [r, g, b, a] = of(dark, half).0;
    assert!(r.abs_diff(0x88) < 3 && g.abs_diff(0x10) < 3 && b.abs_diff(0x18) < 3 && a == 255);
    let sheet = "<style>svg{background:white}</style>";
    assert_eq!(of("", sheet), ([255; 4], vec![]));
    assert_eq!(of("style=\"background:none\"", ""), ([0; 4], vec![]));
    let image = "style=\"background:linear-gradient(red, blue)\"";
    assert_eq!(of(image, ""), ([0; 4], vec!["background"]));
}

#[test]
fn properties_that_have_no_effect_are_reported() {
    let of = |inside: &str| -> Vec<&str> {
        let lacks = drawing(&svg((100, 50), inside)).lacks;
        lacks.names.into_iter().collect()
    };
    let none: [&str; 0] = [];
    for inside in [
        "<text x=\"5\" y=\"20\" text-decoration=\"none\" fill=\"hsl(20 50% 50%)\">a</text>",
        "<g transform=\"scale(2)\" stroke=\"currentColor\" clip-path=\"url(#a)\"/>",
        "<style>rect{fill:rgb(1 2 3 / 50%);stroke:url(#a) !important}</style>",
    ] {
        assert_eq!(of(inside), none, "{inside}");
    }
    assert_eq!(
        of("<text text-decoration=\"underline\">a</text>"),
        ["text-decoration"]
    );
    assert_eq!(
        of("<rect style=\"fill:oklch(0.7 0.1 200);transform:rotate(9deg)\"/>"),
        ["fill", "transform"]
    );
    assert_eq!(of("<tspan baseline-shift=\"sub\"/>"), ["baseline-shift"]);
    assert_eq!(of("<style>rect:nth-child(2){fill:red}</style>"), [":nth-"]);
}

#[test]
fn a_font_that_lacks_one_letter_stays_for_the_others() {
    let file = svg(
        (200, 60),
        "<text font-family=\"Georgia\" font-weight=\"bold\">Solver 가</text>",
    );
    let new = prepared(&file);
    let span = "Solver <tspan style=\"font-family:Malgun Gothic\">가</tspan>";
    assert!(new.contains(span), "{new}");
}

#[test]
fn html_becomes_a_line_of_text() {
    let html = "<div xmlns=\"http://www.w3.org/1999/xhtml\" class=\"b\"><style>p{}</style>\
        <p>시작 A</p><p>둘<br/>B</p></div>";
    let file = svg(
        (200, 60),
        &format!(
            "<style>.l{{font-family:Georgia}}text{{text-anchor:end}}</style>\
             <foreignObject class=\"l\" x=\"10\" y=\"10\" width=\"150\" height=\"40\">{html}</foreignObject>\
             <rect width=\"5\" height=\"5\"/>"
        ),
    );
    let new = prepared(&file);
    assert!(new.contains(".l{font-family:Georgia}"), "{new}");
    assert!(!new.contains("foreignObject") && !new.contains("p{}") && new.contains("<rect "));
    let drawing = drawing(&file);
    assert!(drawing.lacks.html && drawing.lacks.letters.is_empty());
    let picture = draw(&drawing, 2.0);
    assert!(ink(&picture, [20, 20, 380, 40]) > 100);
    // Nothing is left of the place where it starts.
    assert_eq!(ink(&picture, [10, 20, 9, 100]), 0);
}

#[test]
fn broken_files_are_refused() {
    for file in [
        "",
        "가",
        "<svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><g></svg>",
        "<html></html>",
    ] {
        assert!(Drawing::new(file).is_err(), "{file}");
    }
    // Every start of a file with text.
    let file = svg(
        (10, 10),
        "<text style=\"font:1px 가\">가&amp;</text><!-- a --><![CDATA[ ]]>",
    );
    for (end, _) in file.char_indices() {
        let _ = Drawing::new(&file[..end]);
    }
}
