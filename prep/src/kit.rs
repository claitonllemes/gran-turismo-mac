//! O kit do motor: o que o `prep` usa para traduzir e compilar o jogo sem
//! CMake nem Homebrew. Sai do `cmake --install --component kit` (veja o
//! `CMakeLists.txt`) e vai pronto dentro do app:
//!
//! ```text
//! bin/       eerecomp, vurecomp e ninja
//! lib/       libps2runtime.a, libgt4runner.a, libgt4hooks.a, libSDL2.a e
//!            libwgpu_native.a
//! hooks/     ganchos nativos de cada versão do jogo (`<código do disco>.txt`)
//! include/   cabeçalhos do runtime, que o C++ gerado inclui
//! licenses/  licenças do que vai no app
//! id         hash das fontes do motor de onde o kit saiu (`stamp::sources_hash`)
//! ```
//!
//! O jogo é o C++ gerado mais o kit: o `prep` escreve um `build.ninja` que
//! compila o gerado com o `clang++` das Command Line Tools e liga o
//! `gt4-run` com as bibliotecas do kit.

use std::fs;
use std::path::{Path, PathBuf};

use crate::stamp;
use crate::{Result, invalid};

/// Alvos do CMake que entram no kit.
pub const TARGETS: [&str; 7] = [
    "eerecomp",
    "vurecomp",
    "ninja",
    "ps2runtime",
    "gt4runner",
    "gt4hooks",
    "SDL2-static",
];

/// Arquivos que um kit completo tem.
const FILES: [&str; 10] = [
    "bin/eerecomp",
    "bin/vurecomp",
    "bin/ninja",
    "lib/libps2runtime.a",
    "lib/libgt4runner.a",
    "lib/libgt4hooks.a",
    "lib/libSDL2.a",
    "lib/libwgpu_native.a",
    "include/ps2/generated.hpp",
    "id",
];

/// macOS mínimo, o mesmo do `CMAKE_OSX_DEPLOYMENT_TARGET`.
pub const MACOS: &str = "14.0";

/// De onde vem o motor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// O repositório, com o `CMakeLists.txt`: o `prep` compila o kit com
    /// CMake e Ninja na pasta de saída.
    Source(PathBuf),
    /// Um kit pronto, o que vai dentro do app.
    Kit(PathBuf),
}

impl Engine {
    /// O que identifica o motor no carimbo: o hash das fontes do repositório
    /// ou o `id` do kit.
    pub fn id(&self) -> Result<String> {
        match self {
            Engine::Source(source) => stamp::sources_hash(source),
            Engine::Kit(kit) => Kit::new(kit).id(),
        }
    }
}

pub struct Kit {
    pub root: PathBuf,
}

impl Kit {
    pub fn new(root: impl Into<PathBuf>) -> Kit {
        Kit { root: root.into() }
    }

    pub fn eerecomp(&self) -> PathBuf {
        self.root.join("bin/eerecomp")
    }
    pub fn vurecomp(&self) -> PathBuf {
        self.root.join("bin/vurecomp")
    }
    pub fn ninja(&self) -> PathBuf {
        self.root.join("bin/ninja")
    }
    /// Os ganchos nativos de uma versão do jogo; pode não existir.
    pub fn hooks(&self, serial: &str) -> PathBuf {
        self.root.join("hooks").join(format!("{serial}.txt"))
    }
    pub fn id_file(&self) -> PathBuf {
        self.root.join("id")
    }

    pub fn id(&self) -> Result<String> {
        let text = fs::read_to_string(self.id_file()).map_err(|_| self.incomplete("id"))?;
        Ok(text.trim().to_string())
    }

    /// Erro com o primeiro arquivo que falta.
    pub fn check(&self) -> Result<()> {
        match FILES.iter().find(|file| !self.root.join(file).is_file()) {
            Some(file) => Err(self.incomplete(file)),
            None => Ok(()),
        }
    }

    fn incomplete(&self, file: &str) -> crate::Error {
        invalid(crate::tr!(
            "kit do motor incompleto em {}: falta {file}",
            "incomplete engine kit in {}: missing {file}",
            self.root.display()
        ))
    }
}

/// Opções do `clang++` para o C++ gerado; as mesmas do CMake em Release.
const CXXFLAGS: &str = "-O3 -DNDEBUG -std=gnu++20 -arch arm64 \
                        -Wno-unused-label -Wno-unused-variable";

/// Bibliotecas do kit, relativas a ele.
const LIBS: [&str; 5] = [
    "lib/libgt4runner.a",
    "lib/libgt4hooks.a",
    "lib/libps2runtime.a",
    "lib/libSDL2.a",
    "lib/libwgpu_native.a",
];

/// Frameworks do runtime (o `ps2runtime` no `CMakeLists.txt`) e do SDL2
/// estático (o `Libs` do `sdl2.pc`).
const FRAMEWORKS: &str = "-framework Metal -framework MetalFX -framework QuartzCore -framework Foundation \
     -framework CoreFoundation -framework IOKit -framework IOSurface -framework CoreVideo \
     -framework Cocoa -framework ForceFeedback -framework Carbon -framework CoreAudio \
     -framework AudioToolbox -framework AVFoundation -framework GameController \
     -weak_framework CoreHaptics -lobjc";

/// O `build.ninja` do jogo, rodado em `build/`: `kit` é um link para o kit e
/// o C++ gerado fica em `../generated`, então nenhum caminho tem espaço. `units`
/// são os nomes dos `.cpp` gerados.
pub fn build_ninja(units: &[String]) -> String {
    let mut out = format!(
        "# Gerado pelo prep: compila o C++ gerado do jogo e liga o gt4-run com o kit.\n\
         ninja_required_version = 1.10\n\
         cxx = clang++\n\
         cxxflags = {CXXFLAGS} -mmacosx-version-min={MACOS} -I../generated -Ikit/include\n\
         ldflags = -arch arm64 -mmacosx-version-min={MACOS}\n\
         libs = -Wl,-force_load,{} {FRAMEWORKS}\n\
         \n\
         rule cxx\n  \
           command = $cxx -MD -MF $out.d $cxxflags -c $in -o $out\n  \
           depfile = $out.d\n  \
           deps = gcc\n  \
           description = CXX $out\n\
         \n\
         rule link\n  \
           command = $cxx $ldflags -o $out $in $libs\n  \
           description = LINK $out\n\n",
        LIBS.map(|lib| format!("kit/{lib}")).join(" "),
    );
    let mut objects = Vec::new();
    for unit in units {
        let stem = unit.strip_suffix(".cpp").unwrap_or(unit);
        let object = format!("obj/{}.o", escape(stem));
        out.push_str(&format!(
            "build {object}: cxx ../generated/{}\n",
            escape(unit)
        ));
        objects.push(object);
    }
    out.push_str(&format!(
        "\nbuild gt4-run: link {} | {}\ndefault gt4-run\n",
        objects.join(" "),
        LIBS.map(|lib| format!("kit/{lib}")).join(" ")
    ));
    out
}

/// Caminho numa linha `build` do Ninja.
fn escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if matches!(c, '$' | ' ' | ':') {
            out.push('$');
        }
        out.push(c);
    }
    out
}

/// Os `.cpp` gerados, em ordem.
pub fn units(generated: &Path) -> Result<Vec<String>> {
    let mut units: Vec<String> = fs::read_dir(generated)?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".cpp"))
        .collect();
    units.sort();
    Ok(units)
}
