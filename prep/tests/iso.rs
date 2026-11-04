mod common;

use common::{Dir, layer, write};
use prep::Error;
use prep::cnf::{Region, SystemCnf};
use prep::iso::Image;

fn disc() -> Dir {
    Dir::default()
        .file(
            "SYSTEM.CNF",
            "BOOT2 = cdrom0:\\SCUS_123.45;1\r\nVER = 1.00\r\nVMODE = NTSC\r\n",
        )
        .file("SCUS_123.45", vec![0x7f; 5000])
        .dir(
            "DATA",
            Dir::default()
                .file("A.BIN", "a")
                .dir("SUB", Dir::default().file("B.BIN", vec![9; 2048])),
        )
}

#[test]
fn lists_and_reads_files_in_folders() {
    let image = Image::open(write("folders.iso", &layer("TEST", &disc()))).unwrap();
    assert_eq!(image.layers().len(), 1);
    assert_eq!(image.layers()[0].volume, "TEST");

    let files = image.files().unwrap();
    let paths: Vec<&str> = files.iter().map(|e| e.path.as_str()).collect();
    // Na ordem dos registros: o gerador grava as subpastas antes dos arquivos.
    assert_eq!(
        paths,
        ["DATA/SUB/B.BIN", "DATA/A.BIN", "SYSTEM.CNF", "SCUS_123.45"]
    );
    assert!(files.iter().all(|e| e.layer == 0));

    let program = image.find("SCUS_123.45").unwrap().unwrap();
    assert_eq!(program.size, 5000);
    assert_eq!(image.read_file(&program).unwrap(), vec![0x7f; 5000]);
    let nested = image.find("data/sub/b.bin").unwrap().unwrap();
    assert_eq!(image.read_file(&nested).unwrap(), vec![9; 2048]);
}

#[test]
fn find_ignores_case_and_leading_separator() {
    let image = Image::open(write("find.iso", &layer("TEST", &disc()))).unwrap();
    for path in ["system.cnf", "\\SYSTEM.CNF", "/System.Cnf", "DATA\\A.BIN"] {
        assert!(image.find(path).unwrap().is_some(), "{path}");
    }
    assert!(image.find("MISSING.BIN").unwrap().is_none());
    assert!(image.find("DATA").unwrap().is_none());
}

#[test]
fn directory_spanning_several_sectors() {
    let mut root = Dir::default();
    for index in 0..150 {
        root = root.file(
            &format!("FILE_WITH_A_LONG_NAME_{index:03}.DAT"),
            format!("{index}"),
        );
    }
    let image = Image::open(write("big-dir.iso", &layer("TEST", &root))).unwrap();
    let files = image.files().unwrap();
    assert_eq!(files.len(), 150);
    let last = image
        .find("FILE_WITH_A_LONG_NAME_149.DAT")
        .unwrap()
        .unwrap();
    assert_eq!(image.read_file(&last).unwrap(), b"149");
}

#[test]
fn second_layer_of_a_dvd9() {
    let first = layer("TEST", &disc());
    let second = layer(
        "TEST",
        &Dir::default()
            .file("CORE.GT4", "segunda camada")
            .dir("MOVIE", Dir::default().file("M.PSS", "m")),
    );
    let base = first.len() as u64 / 2048;
    let image = Image::open(write("dual.iso", &[first, second].concat())).unwrap();

    assert_eq!(image.layers().len(), 2);
    assert_eq!(image.layers()[1].base, base);
    let core = image.find("CORE.GT4").unwrap().unwrap();
    assert_eq!(core.layer, 1);
    assert!(core.sector > base);
    assert_eq!(image.read_file(&core).unwrap(), b"segunda camada");
    assert_eq!(image.files().unwrap().len(), 6);
}

#[test]
fn extracts_into_the_disc_folders() {
    let image = Image::open(write("extract.iso", &layer("TEST", &disc()))).unwrap();
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("extract");
    let _ = std::fs::remove_dir_all(&root);
    let entry = image.find("DATA/SUB/B.BIN").unwrap().unwrap();
    let path = image.extract(&entry, &root).unwrap();
    assert_eq!(path, root.join("DATA/SUB/B.BIN"));
    assert_eq!(std::fs::read(path).unwrap(), vec![9; 2048]);
}

#[test]
fn system_cnf_from_the_disc() {
    let image = Image::open(write("cnf.iso", &layer("TEST", &disc()))).unwrap();
    let cnf = SystemCnf::read(&image).unwrap();
    assert_eq!(cnf.boot, "SCUS_123.45");
    assert_eq!(cnf.serial(), "SCUS-12345");
    assert_eq!(cnf.region(), Region::NorthAmerica);
    assert!(image.find(&cnf.boot).unwrap().is_some());
}

#[test]
fn disc_without_system_cnf() {
    let image = Image::open(write(
        "no-cnf.iso",
        &layer("TEST", &Dir::default().file("A.BIN", "a")),
    ))
    .unwrap();
    assert!(matches!(SystemCnf::read(&image), Err(Error::Invalid(_))));
}

#[test]
fn not_an_iso() {
    assert!(matches!(
        Image::open(write("small.bin", b"abc")),
        Err(Error::NotIso)
    ));
    assert!(matches!(
        Image::open(write("zeros.bin", &vec![0; 40 * 2048])),
        Err(Error::NotIso)
    ));
}

#[test]
fn unsafe_names_are_rejected() {
    let image = Image::open(write(
        "dotdot.iso",
        &layer("TEST", &Dir::default().file("..", "x")),
    ))
    .unwrap();
    assert!(matches!(image.files(), Err(Error::Invalid(_))));
}

#[test]
fn broken_directory_record_is_an_error() {
    let mut data = layer("TEST", &disc());
    let root =
        u32::from_le_bytes(data[16 * 2048 + 158..16 * 2048 + 162].try_into().unwrap()) as usize;
    data[root * 2048 + 68] = 20; // terceiro registro com tamanho menor que o mínimo
    let image = Image::open(write("broken.iso", &data)).unwrap();
    assert!(matches!(image.files(), Err(Error::Invalid(_))));
}
