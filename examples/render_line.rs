//! Render one specimen line to a PNG: render_line <font file> <face index> <text> <out.png>
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = std::fs::read(&a[1]).unwrap();
    let idx: u32 = a[2].parse().unwrap();
    let meta = typorust::fontmeta::read_faces(&d).into_iter().find(|f| f.face_index == idx).unwrap();
    println!("sample: {}", meta.sample);
    let mut r = typorust::render::Renderer::new();
    let img = r.line(&d, idx, &typorust::render::LineSpec { text: &a[3], sample: &meta.sample, px: 48.0, max_width: 1200, coords: &[] }).unwrap();
    println!("missing {} used_sample {}", img.missing.len(), img.used_sample);
    let gray: Vec<u8> = img.rgba.chunks(4).map(|p| 255 - p[3]).collect();
    let f = std::fs::File::create(&a[4]).unwrap();
    let mut e = png::Encoder::new(f, img.width as u32, img.height as u32);
    e.set_color(png::ColorType::Grayscale);
    e.write_header().unwrap().write_image_data(&gray).unwrap();
}
