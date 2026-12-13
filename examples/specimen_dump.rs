//! Write the classification specimen PNG for a family: specimen_dump <db> <family> <out.png>
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let conn = typorust::db::open(std::path::Path::new(&a[1])).unwrap();
    let faces = typorust::db::load_faces(&conn).unwrap();
    let f = faces.iter().find(|f| f.meta.family == a[2] && f.meta.weight == 400 && !f.meta.italic).or_else(|| faces.iter().find(|f| f.meta.family == a[2])).unwrap();
    println!("{} {:?} idx {}", f.meta.display_name(), f.path(), f.key.face_index);
    let d = std::fs::read(f.path()).unwrap();
    std::fs::write(&a[3], typorust::render::specimen_png(&d, f.key.face_index, &f.meta.coords, &f.meta.sample, true).unwrap()).unwrap();
}
