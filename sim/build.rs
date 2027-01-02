//! Turns params.csv, which holds every number that shapes the game, into constants. Each section
//! becomes a module of `params`, so a missing or mistyped value stops the build.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::{collections::BTreeMap, env, fs, path::Path};

const FILE: &str = "../params.csv";

fn main() {
    println!("cargo::rerun-if-changed={FILE}");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=src");
    let text = fs::read_to_string(FILE).expect("params.csv lies beside the sim folder");
    let mut sections = BTreeMap::<&str, String>::new();
    for (i, line) in text.lines().enumerate().skip(1) {
        // The meaning comes last, so commas in it do no harm.
        let columns: Vec<&str> = line.splitn(5, ',').collect();
        let [section, name, kind, value, meaning] = columns[..] else {
            panic!("params.csv line {}: expected 5 columns", i + 1);
        };
        let number = |ty: &str, text: &str| {
            let whole = !ty.starts_with('f');
            if text.parse::<f64>().is_err() || (whole && text.parse::<u64>().is_err()) {
                panic!("params.csv line {}: {name} cannot be {text:?}", i + 1);
            }
            format!("{text} as {ty}")
        };
        let numbers = || {
            value
                .split(' ')
                .map(|v| number("f32", v))
                .collect::<Vec<_>>()
        };
        let (ty, value) = match kind {
            "text" => continue, // only for the browser
            "pair" if numbers().len() == 2 => {
                ("(f32, f32)".into(), format!("({})", numbers().join(", ")))
            }
            "list" => (
                format!("[f32; {}]", numbers().len()),
                format!("[{}]", numbers().join(", ")),
            ),
            "f32" | "f64" | "usize" | "u32" | "u8" => (kind.to_string(), number(kind, value)),
            _ => panic!("params.csv line {}: {name} is not a {kind}", i + 1),
        };
        let meaning = meaning.trim_matches('"').replace("\"\"", "\"");
        sections.entry(section).or_default().push_str(&format!(
            "/// {meaning}\npub const {name}: {ty} = {value};\n"
        ));
    }
    // Changes with the rules, so that snapshots made by others are not mistaken for ours.
    let mut hash = DefaultHasher::new();
    let mut files: Vec<_> = fs::read_dir("src")
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    files.push(FILE.into());
    files
        .iter()
        .for_each(|file| fs::read(file).unwrap().hash(&mut hash));
    let build = format!("pub const BUILD: u64 = {};\n", hash.finish());
    let code: String = sections
        .iter()
        .map(|(section, code)| format!("pub mod {section} {{\n{code}}}\n"))
        .collect();
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("params.rs"),
        build + &code,
    )
    .unwrap();
}
