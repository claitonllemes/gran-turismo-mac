//! The engine kit: what `prep` uses to translate and build the game without
//! CMake or Homebrew. It comes from `cmake --install --component kit` (see
//! `CMakeLists.txt`) and goes ready-made inside the app:
//!
//! ```text
//! bin/       eerecomp, vurecomp and ninja
//! lib/       libps2runtime.a, libgt4runner.a, libgt4hooks.a and libSDL2.a
//! hooks/     native hooks for each game version (`<disc code>.txt`)
//! include/   runtime headers, which the generated C++ includes
//! licenses/  licenses for what goes in the app
//! id         hash of the engine sources the kit came from (`stamp::sources_hash`)
//! build      build of the repository it came from (`version::Build`); kits
//!            from before it have none
//! ```
//!
//! The game is the generated C++ plus the kit: `prep` writes a `build.ninja` that
//! builds the generated code with the Command Line Tools' `clang++` and links
//! `gt4-run` with the kit's libraries.

use std::fs;
use std::path::{Path, PathBuf};

use crate::stamp;
use crate::version::Build;
use crate::{Result, invalid};

/// CMake targets that go into the kit.
pub const TARGETS: [&str; 7] = [
    "eerecomp",
    "vurecomp",
    "ninja",
    "ps2runtime",
    "gt4runner",
    "gt4hooks",
    "SDL2-static",
];

/// Files a complete kit has.
const FILES: [&str; 9] = [
    "bin/eerecomp",
    "bin/vurecomp",
    "bin/ninja",
    "lib/libps2runtime.a",
    "lib/libgt4runner.a",
    "lib/libgt4hooks.a",
    "lib/libSDL2.a",
    "include/ps2/generated.hpp",
    "id",
];

/// Minimum macOS, the same as `CMAKE_OSX_DEPLOYMENT_TARGET`.
pub const MACOS: &str = "14.0";

/// Where the engine comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// The repository, with `CMakeLists.txt`: `prep` builds the kit with
    /// CMake and Ninja in the output folder.
    Source(PathBuf),
    /// A ready-made kit, the one that goes inside the app.
    Kit(PathBuf),
}

impl Engine {
    /// What identifies the engine in the stamp: the hash of the repository sources
    /// or the kit's `id`.
    pub fn id(&self) -> Result<String> {
        match self {
            Engine::Source(source) => stamp::sources_hash(source),
            Engine::Kit(kit) => Kit::new(kit).id(),
        }
    }

    /// Which build the engine is: git for the repository, the `build` file
    /// for a kit. `None` when unknown (no git, a kit from before the file).
    pub fn build(&self) -> Option<Build> {
        match self {
            Engine::Source(source) => Build::of_repo(source),
            Engine::Kit(kit) => Kit::new(kit).build(),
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
    /// The native hooks of a game version; may not exist.
    pub fn hooks(&self, serial: &str) -> PathBuf {
        self.root.join("hooks").join(format!("{serial}.txt"))
    }
    pub fn id_file(&self) -> PathBuf {
        self.root.join("id")
    }

    pub fn build_file(&self) -> PathBuf {
        self.root.join("build")
    }

    pub fn build(&self) -> Option<Build> {
        Build::parse(&fs::read_to_string(self.build_file()).ok()?)
    }

    pub fn id(&self) -> Result<String> {
        let text = fs::read_to_string(self.id_file()).map_err(|_| self.incomplete("id"))?;
        Ok(text.trim().to_string())
    }

    /// Error with the first missing file.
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

/// `clang++` options for the generated C++; the same as CMake's in Release.
const CXXFLAGS: &str = "-O3 -DNDEBUG -std=gnu++20 -arch arm64 \
                        -Wno-unused-label -Wno-unused-variable";

/// The kit's libraries, relative to it.
const LIBS: [&str; 4] = [
    "lib/libgt4runner.a",
    "lib/libgt4hooks.a",
    "lib/libps2runtime.a",
    "lib/libSDL2.a",
];

/// Runtime and runner frameworks (`ps2runtime` and `gt4runner` in `CMakeLists.txt`; CoreText draws the in-game
/// menu) and static SDL2's (the `Libs` of `sdl2.pc`).
const FRAMEWORKS: &str = "-framework Metal -framework MetalFX -framework QuartzCore -framework Foundation \
     -framework CoreText -framework CoreGraphics -framework ImageIO \
     -framework CoreFoundation -framework IOKit -framework IOSurface -framework CoreVideo \
     -framework Cocoa -framework ForceFeedback -framework Carbon -framework CoreAudio \
     -framework AudioToolbox -framework AVFoundation -framework GameController \
     -weak_framework CoreHaptics -lobjc";

/// `gt4-run` inside its app bundle, relative to `build/`. The bundle gives it a bundle identifier: macOS 27 stores
/// the controller's per-app Home button setting by identifier, and without one it never lets the game take the
/// button (#120).
pub const RUNNER: &str = "GT4.app/Contents/MacOS/gt4-run";

/// The runner bundle's identifier: the launcher's (`package`'s `IDENTIFIER`). The player allows the Home button
/// once, for "Gran Turismo 4", the app in Applications, which is easy to add to System Settings' Home Button
/// Overrides; a separate identifier would mean finding this bundle in a hidden folder. Sharing it with the running
/// launcher leaves the game an empty Metal shader cache, which costs nothing because the renderer keeps its
/// pipelines in its own binary archive (`~/Library/Caches/GT4`).
pub const RUNNER_IDENTIFIER: &str = "com.github.claitonllemes.gt4";

/// The runner bundle's `Info.plist`. The category and the GameController keys declare a game: with them, a Home
/// press the game did not get brings up the Game Overlay over the game instead of the Games app.
pub fn runner_info_plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>gt4-run</string>
    <key>CFBundleIdentifier</key><string>{RUNNER_IDENTIFIER}</string>
    <key>CFBundleName</key><string>Gran Turismo 4</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>{version}</string>
    <key>LSMinimumSystemVersion</key><string>{MACOS}</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.racing-games</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>GCSupportsControllerUserInteraction</key><true/>
    <key>GCSupportsGameMode</key><true/>
    <key>GCSupportedGameControllers</key>
    <array><dict><key>ProfileName</key><string>ExtendedGamepad</string></dict></array>
</dict>
</plist>
"#
    )
}

/// The game's `build.ninja`, run in `build/`: `kit` is a link to the kit and
/// the generated C++ is in `../generated`, so no path has a space. `units`
/// are the names of the generated `.cpp` files.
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
        "\nbuild {RUNNER}: link {} | {}\ndefault {RUNNER}\n",
        objects.join(" "),
        LIBS.map(|lib| format!("kit/{lib}")).join(" ")
    ));
    out
}

/// A path on a Ninja `build` line.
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

/// The generated `.cpp` files, in order.
pub fn units(generated: &Path) -> Result<Vec<String>> {
    let mut units: Vec<String> = fs::read_dir(generated)?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".cpp"))
        .collect();
    units.sort();
    Ok(units)
}
