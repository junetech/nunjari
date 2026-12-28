use std::sync::mpsc::Receiver as Wakes;

use super::*;
use crate::render::tests::TempDir;
use crate::svg::tests::{JPEG, PNG, svg};

/// Files of one kind each. They are made here, because the repository holds no images for tests.
pub mod files {
    use super::*;

    /// Red on the left and blue on the right, or transparent in place of blue.
    pub fn halves(w: u32, h: u32, is_clear: bool) -> Vec<u8> {
        let right = if is_clear { [0; 4] } else { [0, 0, 255, 255] };
        let pixel = |i: u32| {
            if i % w < w / 2 {
                [255, 0, 0, 255]
            } else {
                right
            }
        };
        (0..w * h).flat_map(pixel).collect()
    }

    pub fn png(w: u32, h: u32) -> Vec<u8> {
        rune::encode_png_rgba8(w, h, &halves(w, h, false)).unwrap()
    }

    pub fn base64(text: &str) -> Vec<u8> {
        let value = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        let digits: Vec<u32> = (text.bytes().filter(|&c| c != b'='))
            .map(|c| u32::from(value(c)))
            .collect();
        let bytes = digits.chunks(4).flat_map(|four| {
            let all = (0..4).fold(0, |all, i| all << 6 | four.get(i).copied().unwrap_or(0));
            let bytes = [(all >> 16) as u8, (all >> 8) as u8, all as u8];
            bytes.into_iter().take(four.len() - 1)
        });
        bytes.collect()
    }

    fn crc(data: &[u8]) -> u32 {
        !data.iter().fold(!0, |crc, &b| {
            (0..8).fold(crc ^ u32::from(b), |c, _| {
                c >> 1 ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1))
            })
        })
    }

    fn chunk(name: &[u8], data: &[u8]) -> Vec<u8> {
        let body = [name, data].concat();
        let length = (data.len() as u32).to_be_bytes();
        [&length[..], &body, &crc(&body).to_be_bytes()].concat()
    }

    /// The chunks of a PNG file: names and contents.
    fn chunks(png: &[u8]) -> Vec<(&[u8], &[u8])> {
        let mut rest = &png[8..];
        let mut all = Vec::new();
        while rest.len() >= 12 {
            let length = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            all.push((&rest[4..8], &rest[8..8 + length]));
            rest = &rest[length + 12..];
        }
        all
    }

    /// Two frames: the first one is `png`, and the second one has another size.
    pub fn apng(w: u32, h: u32) -> Vec<u8> {
        let first = png(w, h);
        let data = |png: &[u8]| -> Vec<u8> {
            let all = chunks(png).into_iter().filter(|c| c.0 == b"IDAT");
            all.flat_map(|c| c.1.to_vec()).collect()
        };
        let header = chunks(&first)[0].1.to_vec();
        let frame = |n: u32, w: u32, h: u32| {
            let numbers = [n, w, h, 0, 0].map(u32::to_be_bytes).concat();
            chunk(b"fcTL", &[&numbers[..], &[0, 1, 0, 10, 0, 0]].concat())
        };
        let blue = rune::encode_png_rgba8(1, 1, &[0, 0, 255, 255]).unwrap();
        [
            first[..8].to_vec(),
            chunk(b"IHDR", &header),
            chunk(b"acTL", &[2u32.to_be_bytes(), 0u32.to_be_bytes()].concat()),
            frame(0, w, h),
            chunk(b"IDAT", &data(&first)),
            frame(1, 1, 1),
            chunk(b"fdAT", &[&2u32.to_be_bytes()[..], &data(&blue)].concat()),
            chunk(b"IEND", &[]),
        ]
        .concat()
    }

    pub fn bmp(w: u32, h: u32) -> Vec<u8> {
        let row = (w as usize * 3).next_multiple_of(4);
        let size = 54 + row * h as usize;
        let mut file = b"BM".to_vec();
        for number in [
            size as u32,
            0,
            54,
            40,
            w,
            h,
            1 | 24 << 16,
            0,
            0,
            2835,
            2835,
            0,
            0,
        ] {
            file.extend(number.to_le_bytes());
        }
        let pixels = halves(w, h, false);
        for y in (0..h as usize).rev() {
            let start = file.len();
            for p in pixels[y * w as usize * 4..][..w as usize * 4].chunks(4) {
                file.extend([p[2], p[1], p[0]]);
            }
            file.resize(start + row, 0);
        }
        file
    }

    /// Frames of 16 × 8 pixels: red, then blue.
    pub fn gif(frames: usize) -> Vec<u8> {
        let mut file = b"GIF89a\x10\0\x08\0\x80\0\0\xFF\0\0\0\0\xFF".to_vec();
        file.extend(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0");
        for frame in 0..frames {
            file.extend(b"\x21\xF9\x04\x04\x05\0\0\0\x2C\0\0\0\0\x10\0\x08\0\0\x02");
            // Codes of three bits. A clear code before every pair keeps them at this length.
            let mut bits: Vec<bool> = Vec::new();
            let mut code = |c: usize| bits.extend((0..3).map(|i| c >> i & 1 == 1));
            for _ in 0..64 {
                code(4);
                code(frame % 2);
                code(frame % 2);
            }
            code(5);
            let byte = |b: &[bool]| (b.iter().rev()).fold(0u8, |all, &b| all << 1 | u8::from(b));
            let data: Vec<u8> = bits.chunks(8).map(byte).collect();
            file.push(data.len() as u8);
            file.extend(data);
            file.push(0);
        }
        file.push(0x3B);
        file
    }

    /// Icons of several sizes. `kind` is 1 for an icon and 2 for a cursor.
    pub fn ico(kind: u8, sizes: &[u32]) -> Vec<u8> {
        let mut file = vec![0, 0, kind, 0, sizes.len() as u8, 0];
        let images: Vec<Vec<u8>> = sizes.iter().map(|&s| png(s, s)).collect();
        let mut at = 6 + 16 * sizes.len();
        for (size, image) in sizes.iter().zip(&images) {
            file.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
            file.extend((image.len() as u32).to_le_bytes());
            file.extend((at as u32).to_le_bytes());
            at += image.len();
        }
        file.extend(images.concat());
        file
    }

    pub fn icns() -> Vec<u8> {
        let image = png(256, 256);
        let length = |n: usize| (n as u32).to_be_bytes().to_vec();
        [
            b"icns".to_vec(),
            length(image.len() + 16),
            b"ic08".to_vec(),
            length(image.len() + 8),
            image,
        ]
        .concat()
    }

    /// Images of 16 × 8 pixels: lossy, lossless and transparent on the right, and an animation from
    /// red to blue.
    pub const WEBP: [&str; 3] = [
        "UklGRkQAAABXRUJQVlA4IDgAAAAwAgCdASoQAAgAAMASJaACdLoB+AH4gARoAAD+/Suf/9+gm/93m/10S8z/60c//rRlcH9aOb+gAA==",
        "UklGRiQAAABXRUJQVlA4TBcAAAAvD8ABEA8Q8x/zHwyxYDJ/6c4UIvofOQA=",
        "UklGRoQAAABXRUJQVlA4WAoAAAACAAAADwAABwAAQU5JTQYAAAAAAAAAAABBTk1GKAAAAAAAAAAAAA8AAAcAAGQAAAJWUDhMDwAAAC8PwAEABxD9j/4HIqL/AQBBTk1GKAAAAAAAAAAAAA8AAAcAAGQAAABWUDhMDwAAAC8PwAEABxDR//4HIqL/AQA=",
    ];

    /// A JPEG image of 16 × 8 pixels that is stored with this EXIF orientation.
    pub fn turned(orientation: u8) -> Vec<u8> {
        let jpeg = base64(JPEG);
        let mut exif = b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
        let length = (exif.len() as u16 + 2).to_be_bytes();
        [&jpeg[..2], &[0xFF, 0xE1], &length, &exif, &jpeg[2..]].concat()
    }

    /// Without compression, which the format allows.
    pub fn gzip(data: &[u8]) -> Vec<u8> {
        let mut file = b"\x1F\x8B\x08\0\0\0\0\0\0\xFF".to_vec();
        let mut parts = data.chunks(60_000).peekable();
        while let Some(part) = parts.next() {
            let length = part.len() as u16;
            file.push(u8::from(parts.peek().is_none()));
            file.extend(length.to_le_bytes());
            file.extend((!length).to_le_bytes());
            file.extend(part);
        }
        file.extend(crc(data).to_le_bytes());
        file.extend((data.len() as u32).to_le_bytes());
        file
    }
}

fn is_red(pixel: &[u8]) -> bool {
    pixel[0] > 180 && pixel[1] < 90 && pixel[2] < 90 && pixel[3] == 255
}

fn is_blue(pixel: &[u8]) -> bool {
    pixel[0] < 90 && pixel[1] < 90 && pixel[2] > 180 && pixel[3] == 255
}

/// The size, and the first and the last pixel.
fn read(data: &[u8]) -> ((u32, u32), Vec<u8>, Vec<u8>) {
    let size = size_of(data).unwrap();
    let (w, h, rgba) = decode(data, (u32::MAX, u32::MAX)).unwrap();
    assert_eq!((w as f32, h as f32), size);
    assert_eq!(rgba.len(), (w * h * 4) as usize);
    let last = rgba[rgba.len() - 4..].to_vec();
    ((w, h), rgba[..4].to_vec(), last)
}

#[test]
fn reads_all_formats() {
    for (name, data, size) in [
        ("png", files::png(30, 20), (30, 20)),
        ("small png", files::base64(PNG), (16, 8)),
        ("apng", files::apng(30, 20), (30, 20)),
        ("jpeg", files::base64(JPEG), (16, 8)),
        ("bmp", files::bmp(31, 20), (31, 20)),
        ("webp", files::base64(files::WEBP[0]), (16, 8)),
        ("ico", files::ico(1, &[16, 48, 32]), (48, 48)),
        ("cur", files::ico(2, &[32]), (32, 32)),
        ("icns", files::icns(), (256, 256)),
    ] {
        let (found, first, last) = read(&data);
        assert_eq!(found, size, "{name}");
        assert!(
            is_red(&first) && is_blue(&last),
            "{name}: {first:?} {last:?}"
        );
    }
    // Only the first frame of an animation.
    for frames in [1, 2, 50] {
        let (size, first, last) = read(&files::gif(frames));
        assert_eq!(size, (16, 8));
        assert!(is_red(&first) && is_red(&last), "{first:?} {last:?}");
    }
    let (_, first, last) = read(&files::base64(files::WEBP[2]));
    assert!(is_red(&first) && is_red(&last), "{first:?} {last:?}");
    let (_, first, last) = read(&files::base64(files::WEBP[1]));
    assert!(is_red(&first) && last[3] == 0);
}

#[test]
fn turns_photos_as_the_camera_says() {
    for (orientation, size, red_first) in [
        (1, (16, 8), true),
        (3, (16, 8), false),
        (6, (8, 16), true),
        (8, (8, 16), false),
    ] {
        let (found, first, last) = read(&files::turned(orientation));
        assert_eq!(found, size, "{orientation}");
        assert_eq!(
            (is_red(&first), is_red(&last)),
            (red_first, !red_first),
            "{orientation}"
        );
    }
}

#[test]
fn reduces_to_the_size_on_screen() {
    let png = files::png(1000, 501);
    for (within, size) in [
        ((2000, 1002), (1000, 501)),
        ((1000, 501), (1000, 501)),
        ((333, 167), (333, 167)),
        ((3, 2), (3, 2)),
    ] {
        let (w, h, rgba) = decode(&png, within).unwrap();
        assert_eq!((w, h), size);
        assert!(is_red(&rgba) && is_blue(&rgba[rgba.len() - 4..]));
    }
    let tall = files::png(20, 3000);
    assert_eq!(decode(&tall, (1, 150)).map(|d| (d.0, d.1)), Ok((1, 150)));
}

#[test]
fn refuses_images_that_need_too_much_memory() {
    // The header is enough to know.
    let header = |w: u32, h: u32| {
        let mut png = files::png(2, 2);
        png[16..20].copy_from_slice(&w.to_be_bytes());
        png[20..24].copy_from_slice(&h.to_be_bytes());
        png
    };
    let large = |w, h| Err(language::large_image(w, h));
    assert_eq!(size_of(&header(30_000, 20_000)), large(30_000, 20_000));
    assert_eq!(size_of(&header(70_000, 10)), large(70_000, 10));
    assert_eq!(size_of(&header(20_000, 10_000)), Ok((20_000.0, 10_000.0)));
    assert_eq!(largest((20_000, 10_000), 8192, u64::MAX), (8192, 4096));
    assert_eq!(largest((10_000, 10_000), 8192, 32 << 20), (2896, 2896));
    assert_eq!(largest((100, 50), 8192, 32 << 20), (100, 50));
    assert_eq!(largest((60_000, 2), 8192, 32 << 20), (8192, 1));
}

#[test]
fn a_part_is_cut_out_of_the_image() {
    let png = files::png(100, 50);
    let mut decoded = None;
    let mut part = |of, at| {
        let area = Area::Part { of, at };
        part_of_image(&mut decoded, &png, Job { version: 1, area }, of, at).unwrap()
    };
    let image = part((100, 50), [40, 10, 20, 5]);
    assert_eq!((image.width, image.height), (20, 5));
    assert_eq!(image.at, [0.4, 0.2, 0.2, 0.1]);
    assert!(is_red(&image.rgba[9 * 4..]) && is_blue(&image.rgba[10 * 4..]));
    // Zoomed in, whole pixels of the image are used.
    let image = part((1000, 500), [495, 0, 9, 11]);
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(image.at, [0.49, 0.0, 0.02, 0.04]);
    assert!(is_red(&image.rgba) && is_blue(&image.rgba[4..]));
    // Zoomed out, the image is reduced first.
    let image = part((50, 25), [20, 5, 10, 5]);
    assert_eq!((image.width, image.height), (10, 5));
    assert!(is_red(&image.rgba[4 * 4..]) && is_blue(&image.rgba[5 * 4..]));
}

#[test]
fn an_image_that_was_decoded_whole_serves_every_larger_size() {
    let decoded = |own: (u32, u32), within| Decoded {
        width: own.0,
        height: own.1,
        rgba: Vec::new(),
        within,
    };
    let whole = decoded((100, 50), (400, 200));
    assert!(whole.serves((400, 200)) && whole.serves((800, 400)) && whole.serves((100, 50)));
    assert!(!whole.serves((90, 45)));
    let reduced = decoded((90, 45), (90, 45));
    assert!(reduced.serves((90, 45)) && !reduced.serves((95, 48)));
}

#[test]
fn a_board_is_chosen_for_transparent_images() {
    let pixels = |all: &[([u8; 4], usize)]| -> Vec<u8> {
        all.iter().flat_map(|(p, n)| p.repeat(*n)).collect()
    };
    let (clear, black, white) = ([0; 4], [0, 0, 0, 255], [255; 4]);
    let (red, gray) = ([255, 0, 0, 255], [200, 200, 200, 90]);
    assert_eq!(board(&pixels(&[(black, 9), (white, 9)])), None);
    assert_eq!(
        board(&pixels(&[(clear, 90), (black, 5)])),
        Some(Board::Light)
    );
    assert_eq!(
        board(&pixels(&[(clear, 90), (white, 5), (gray, 3)])),
        Some(Board::Dark)
    );
    assert_eq!(
        board(&pixels(&[(clear, 90), (white, 90), (black, 5)])),
        Some(Board::Light)
    );
    assert_eq!(
        board(&pixels(&[(clear, 90), (white, 90), (red, 50)])),
        Some(Board::Dark)
    );
    assert_eq!(board(&pixels(&[(clear, 90), (red, 5)])), Some(Board::Light));
    assert_eq!(board(&pixels(&[(clear, 9)])), Some(Board::Light));
}

struct Reader {
    decoder: Decoder,
    wakes: Wakes<()>,
}

impl Reader {
    fn start(at: Option<Location>) -> Self {
        let (tx, wakes) = channel();
        let decoder = Decoder::start(at, move || tx.send(()).unwrap()).unwrap();
        Reader { decoder, wakes }
    }

    fn next(&self) -> Event {
        let wait = Duration::from_secs(20);
        self.wakes.recv_timeout(wait).expect("an event");
        self.decoder.next_event().unwrap()
    }

    fn is_quiet(&self, time: Duration) -> bool {
        self.wakes.recv_timeout(time).is_err()
    }

    fn info(&self) -> Info {
        match self.next() {
            Event::Loaded(info, _) => info,
            Event::Failed(message) => panic!("{message}"),
            _ => panic!("another event"),
        }
    }

    /// Asks for the whole picture and waits for it.
    fn draw(&self, version: u64, w: u32, h: u32) -> Image {
        let area = Area::Whole(w, h);
        self.decoder.set_jobs(vec![Job { version, area }], true);
        self.image()
    }

    fn image(&self) -> Image {
        match self.next() {
            Event::Drawn(image) => image,
            Event::Loaded(_, Some(image)) => image,
            Event::Failed(message) => panic!("{message}"),
            _ => panic!("another event"),
        }
    }
}

#[test]
fn reads_a_file_again_when_it_changes() {
    let dir = TempDir::new("그림 폴더");
    let path = dir.0.join("그림 1.PNG");
    std::fs::write(&path, files::png(40, 20)).unwrap();
    let reader = Reader::start(Some(Location::Local(path.clone())));
    let info = reader.info();
    assert_eq!((info.size, info.is_drawing), ((40.0, 20.0), false));
    let image = reader.draw(1, 20, 10);
    assert_eq!((image.width, image.height, image.board), (20, 10, None));
    reader.decoder.reload();
    assert!(matches!(reader.next(), Event::Same));

    // Another size. The pixels come at once, within the same longer side.
    std::fs::write(&path, files::bmp(30, 60)).unwrap();
    reader.decoder.reload();
    let Event::Loaded(info, Some(image)) = reader.next() else {
        panic!("no picture");
    };
    assert_eq!((info.version, info.size), (2, (30.0, 60.0)));
    assert_eq!((image.width, image.height), (10, 20));

    // A job for the previous picture is not done.
    let area = Area::Whole(5, 5);
    reader
        .decoder
        .set_jobs(vec![Job { version: 1, area }], true);
    assert!(reader.is_quiet(Duration::from_millis(300)));
}

#[test]
fn an_incomplete_file_does_not_replace_the_picture() {
    let dir = TempDir::new("incomplete");
    let path = dir.0.join("a.png");
    let whole = files::png(400, 300);
    std::fs::write(&path, &whole).unwrap();
    let reader = Reader::start(Some(Location::Local(path.clone())));
    reader.info();
    reader.draw(1, 400, 300);
    for part in [0, 10, 40, whole.len() / 2, whole.len() - 20] {
        std::fs::write(&path, &whole[..part]).unwrap();
        reader.decoder.reload();
        assert!(reader.is_quiet(Duration::from_millis(250)), "{part}");
    }
    // The rest arrives without a new event, and the next attempt finds it.
    std::fs::write(&path, &whole).unwrap();
    assert_eq!(reader.info().version, 2);
}

#[test]
fn a_file_that_is_gone_comes_back() {
    let dir = TempDir::new("gone");
    let path = dir.0.join("a.png");
    let reader = Reader::start(Some(Location::Local(path.clone())));
    let Event::Failed(message) = reader.next() else {
        panic!("there is no file");
    };
    assert_eq!(message, language::no_file());
    std::fs::write(&path, files::png(4, 4)).unwrap();
    reader.decoder.reload();
    assert_eq!(reader.info().size, (4.0, 4.0));
    std::fs::write(&path, "text").unwrap();
    reader.decoder.reload();
    // Damaged for good: reported after the last attempt.
    assert!(matches!(reader.next(), Event::Failed(_)));
}

#[test]
fn a_hidden_picture_comes_back_with_the_next_job() {
    let dir = TempDir::new("hidden");
    let path = dir.0.join("a.png");
    std::fs::write(&path, files::png(40, 20)).unwrap();
    let reader = Reader::start(Some(Location::Local(path.clone())));
    reader.info();
    reader.draw(1, 40, 20);
    reader.decoder.release();
    assert!(reader.is_quiet(Duration::from_millis(100)));
    // The file is read again, and it is another one.
    std::fs::write(&path, files::png(20, 40)).unwrap();
    let image = reader.draw(1, 40, 20);
    assert_eq!((image.job.version, image.width, image.height), (2, 20, 40));
}

#[test]
fn the_thread_ends_with_the_tab() {
    let dir = TempDir::new("closed");
    let path = dir.0.join("a.png");
    std::fs::write(&path, files::png(40, 20)).unwrap();
    for at in [Some(Location::Local(path)), None] {
        let reader = Reader::start(at.clone());
        if at.is_some() {
            reader.info();
        }
        let shared = Arc::downgrade(&reader.decoder.shared);
        drop(reader);
        let start = Instant::now();
        while shared.upgrade().is_some() {
            assert!(start.elapsed() < Duration::from_secs(5), "still running");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn waits_until_the_zoom_is_still() {
    let dir = TempDir::new("zoom");
    let path = dir.0.join("a.png");
    std::fs::write(&path, files::png(400, 200)).unwrap();
    let reader = Reader::start(Some(Location::Local(path)));
    reader.info();
    reader.draw(1, 400, 200);
    for width in (100..200).step_by(10) {
        let area = Area::Whole(width, width / 2);
        reader
            .decoder
            .set_jobs(vec![Job { version: 1, area }], false);
        std::thread::sleep(Duration::from_millis(10));
    }
    // Only the last size is drawn.
    assert_eq!(reader.image().width, 190);
    assert!(reader.is_quiet(Duration::from_millis(300)));
}

#[test]
fn shows_drawings_from_files_and_from_texts() {
    let circle = svg((30, 20), "<circle cx=\"15\" cy=\"10\" r=\"9\"/>");
    let dir = TempDir::new("drawing");
    let path = dir.0.join("a.SVGZ");
    std::fs::write(&path, files::gzip(circle.as_bytes())).unwrap();
    let file = Reader::start(Some(Location::Local(path)));
    let text = Reader::start(None);
    text.decoder.set_text(Arc::new(Text::new(circle)));
    for reader in [&file, &text] {
        let info = reader.info();
        assert_eq!((info.size, info.is_drawing), ((30.0, 20.0), true));
        // Larger than its own size, and not blurred.
        let image = reader.draw(1, 300, 200);
        assert_eq!((image.width, image.board), (300, Some(Board::Light)));
        let is_partly = |p: &[u8]| (1..255).contains(&p[3]);
        let edge = image.rgba.chunks(4).filter(|p| is_partly(p)).count();
        assert!(edge < 1500, "{edge}");
        reader.decoder.release();
        assert_eq!(reader.draw(1, 60, 40).width, 60);
    }
    let area = Area::Part {
        of: (3000, 2000),
        at: [1500, 100, 200, 300],
    };
    text.decoder.set_jobs(vec![Job { version: 1, area }], true);
    let image = text.image();
    assert_eq!((image.width, image.height, image.at[0]), (200, 300, 0.5));

    // A text that cannot be drawn is reported only if no better one follows.
    let new = |body: &str| text.decoder.set_text(Arc::new(Text::new(body.to_owned())));
    new("<svg xmlns=\"http://www.w3.org/2000/svg\"><g>");
    assert!(text.is_quiet(Duration::from_millis(300)));
    new(&svg((9, 9), "<g/>"));
    assert_eq!(text.info().size, (9.0, 9.0));
    new("<svg");
    assert!(matches!(text.next(), Event::Failed(_)));
}

#[test]
fn files_from_servers_stay_in_memory_up_to_a_limit() {
    let first = Kept::new(MOST_KEPT - 10).expect("room");
    assert!(Kept::new(11).is_none());
    let second = Kept::new(10).expect("room");
    drop(first);
    assert!(Kept::new(MOST_KEPT - 10).is_some());
    drop(second);
}

#[test]
#[ignore = "needs a server"]
fn server_images_are_transferred_once() {
    let server = crate::server_tests::Server::alone();
    server.write("그림 1.PNG", &files::png(40, 20));
    let reader = Reader::start(Some(server.at("그림 1.PNG")));
    assert_eq!(reader.info().size, (40.0, 20.0));
    assert_eq!(reader.draw(1, 40, 20).width, 40);
    // The tab is hidden, and the picture comes back from memory: the server has no file.
    reader.decoder.release();
    server.run("rm *.PNG");
    let image = reader.draw(1, 20, 10);
    assert_eq!((image.job.version, image.width), (1, 20));
    // Another file with the same name.
    server.write("그림 1.PNG", &files::gif(2));
    reader.decoder.reload();
    let info = reader.info();
    assert_eq!((info.version, info.size), (2, (16.0, 8.0)));
    reader.decoder.reload();
    assert!(matches!(reader.next(), Event::Same));
}
