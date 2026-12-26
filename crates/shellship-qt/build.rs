//! Writes `include/bridge.h`, beside the library: the C++ of what is `extern "C"` here, and of the enums that are drawn.

use std::path::Path;

/// C++ of its own for these: a text that Qt's strings are made of, and a list for a loop.
const TEXT: &str = "    Text() : at(nullptr), size(0) {}
    Text(const QByteArray &b) : at(reinterpret_cast<const uint8_t *>(b.constData())), size(b.size()) {}
    QByteArray bytes() const { return QByteArray(reinterpret_cast<const char *>(at), qsizetype(size)); }
    operator QString() const { return QString::fromUtf8(reinterpret_cast<const char *>(at), qsizetype(size)); }
    bool empty() const { return size == 0; }
    bool there() const { return at != nullptr; }";
const LIST: &str = "    const T *begin() const { return at; }
    const T *end() const { return at + size; }
    const T &operator[](uintptr_t n) const { return at[n]; }
    bool there() const { return at != nullptr; }";

#[path = "../shellship-ui/src/words.rs"]
#[allow(dead_code)] // Only `ALL` is for here.
mod words;

fn main() {
    let own = ["bridge", "exec", "lists", "menus", "start", "system", "user"].map(|n| format!("src/{n}.rs"));
    let drawn = ["draw", "menu"].map(|n| format!("../shellship-ui/src/{n}.rs"));
    let fixed: String = words::ALL.iter().map(|(name, text)| format!("inline const QString {name} = QStringLiteral({text:?});\n")).collect();
    let mut config = cbindgen::Config {
        language: cbindgen::Language::Cxx,
        pragma_once: true,
        namespace: Some("bridge".into()),
        sys_includes: vec!["QByteArray".into(), "QString".into()],
        after_includes: Some(format!("\nnamespace word {{\n{fixed}}}\n")),
        ..Default::default()
    };
    config.export.body.insert("Text".into(), TEXT.into());
    config.export.body.insert("List".into(), LIST.into());
    let mut header = cbindgen::Builder::new().with_config(config);
    println!("cargo:rerun-if-changed=../shellship-ui/src/words.rs");
    for s in own.iter().chain(&drawn) {
        println!("cargo:rerun-if-changed={s}");
        header = header.with_src(s);
    }
    let out = std::env::var("OUT_DIR").expect("cargo sets it");
    // <target>/release/build/…/out
    let folder = Path::new(&out).ancestors().find(|a| a.ends_with("build")).expect("cargo's folders").with_file_name("include");
    std::fs::create_dir_all(&folder).expect("the folder of the header");
    header.generate().expect("the header").write_to_file(folder.join("bridge.h"));
}
