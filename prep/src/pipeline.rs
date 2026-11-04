//! `prep gt4 <ISO>`: do disco do jogador ao `gt4-run` compilado.
//!
//! Tudo vai para uma pasta só, por padrão `~/Library/Application Support/GT4/`:
//!
//! ```text
//! disc.iso       link para o ISO do jogador
//! core.elf       o CORE.GT4 descompactado, que é o que o recompilador lê
//! entries.txt    funções que só a exploração achou (cresce a cada preparação)
//! memcard.ps2    memory card do jogador (o prep só lê, para semear a exploração)
//! generated/     C++ gerado pelo eerecomp e pelo vurecomp
//! vu1/           microprogramas da VU1 gravados na exploração
//! build/         árvore do CMake; o jogo fica em build/gt4-run
//! explore/       última rodada: log, faltas, memory card e quadros
//! logs/          saída do CMake, do Ninja e dos recompiladores
//! ```

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::cnf::{Region, SystemCnf};
use crate::core_gt4::Core;
use crate::events::{Event, Step};
use crate::explore;
use crate::iso::Image;
use crate::{Error, Result, invalid};

pub struct Config {
    pub iso: PathBuf,
    /// Pasta de saída.
    pub root: PathBuf,
    /// Raiz do repositório, com o `CMakeLists.txt`.
    pub source: PathBuf,
    /// Memory card para semear a exploração; sem ele, usa `root/memcard.ps2`
    /// se existir.
    pub memcard: Option<PathBuf>,
    /// Quadros por rodada de exploração.
    pub frames: u32,
    /// Rodadas de exploração, no máximo.
    pub rounds: u32,
    /// Roteiro de botões (`quadro:botão`); vazio usa o padrão.
    pub presses: Vec<String>,
    pub explore: bool,
}

impl Config {
    pub fn new(
        iso: impl Into<PathBuf>,
        root: impl Into<PathBuf>,
        source: impl Into<PathBuf>,
    ) -> Config {
        Config {
            iso: iso.into(),
            root: root.into(),
            source: source.into(),
            memcard: None,
            frames: 7200,
            rounds: 8,
            presses: Vec::new(),
            explore: true,
        }
    }
}

/// `~/Library/Application Support/GT4`.
pub fn default_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(Path::new(&home).join("Library/Application Support/GT4"))
}

/// Caminhos dentro da pasta de saída.
pub struct Layout {
    pub root: PathBuf,
}

impl Layout {
    pub fn disc(&self) -> PathBuf {
        self.root.join("disc.iso")
    }
    pub fn elf(&self) -> PathBuf {
        self.root.join("core.elf")
    }
    pub fn entries(&self) -> PathBuf {
        self.root.join("entries.txt")
    }
    pub fn memcard(&self) -> PathBuf {
        self.root.join("memcard.ps2")
    }
    pub fn generated(&self) -> PathBuf {
        self.root.join("generated")
    }
    pub fn vu1(&self) -> PathBuf {
        self.root.join("vu1")
    }
    pub fn build(&self) -> PathBuf {
        self.root.join("build")
    }
    pub fn runner(&self) -> PathBuf {
        self.build().join("gt4-run")
    }
    pub fn explore(&self) -> PathBuf {
        self.root.join("explore")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
}

pub fn run(config: &Config, emit: &mut dyn FnMut(Event)) -> Result<()> {
    Pipeline {
        config,
        layout: Layout {
            root: config.root.clone(),
        },
        emit,
        configured: None,
    }
    .run()
}

struct Pipeline<'a> {
    config: &'a Config,
    layout: Layout,
    emit: &'a mut dyn FnMut(Event),
    /// Se a árvore do CMake já foi configurada, e se com o C++ gerado.
    configured: Option<bool>,
}

impl Pipeline<'_> {
    fn run(mut self) -> Result<()> {
        if !self.config.source.join("CMakeLists.txt").is_file() {
            return Err(invalid(format!(
                "{} não é o repositório do gran-turismo-mac (falta o CMakeLists.txt)",
                self.config.source.display()
            )));
        }
        for dir in [
            self.layout.root.clone(),
            self.layout.generated(),
            self.layout.logs(),
            self.layout.explore(),
        ] {
            fs::create_dir_all(dir)?;
        }

        self.step(Step::Disc);
        let image = Image::open(&self.config.iso)?;
        let cnf = SystemCnf::read(&image)?;
        let serial = cnf.serial();
        self.info(format!("{serial}, {}", cnf.region().name()));
        if cnf.region() != Region::NorthAmerica {
            self.warn("só a versão americana (SCUS-97328) foi testada");
        }
        link_disc(&self.config.iso, &self.layout.disc())?;

        self.step(Step::Core);
        let entry = image
            .find("CORE.GT4")?
            .ok_or_else(|| invalid("o disco não tem CORE.GT4: não é o Gran Turismo 4"))?;
        let core = Core::parse(&image.read_file(&entry)?)?;
        write_if_changed(&self.layout.elf(), &core.elf())?;
        self.info(format!(
            "entrada 0x{:08x}, {} segmentos",
            core.entry,
            core.segments.len()
        ));
        drop(image);

        self.step(Step::Tools);
        self.configure(false)?;
        self.ninja(&["eerecomp", "vurecomp"])?;

        self.step(Step::Translate);
        if !self.layout.entries().exists() {
            fs::write(self.layout.entries(), "")?;
        }
        self.translate()?;

        self.step(Step::Explore);
        if self.config.explore {
            self.explore(&serial)?;
        } else {
            self.info("pulada (--no-explore)");
        }

        self.step(Step::Vu);
        let recorded = count_programs(&self.layout.vu1());
        if recorded > 0 {
            let out = self.tool(
                "vurecomp",
                Command::new(self.layout.build().join("vurecomp"))
                    .arg(self.layout.vu1())
                    .arg(self.layout.generated()),
            )?;
            self.info(last_line(&out));
        } else {
            self.info("nenhum gravado: o gt4-run interpreta os microprogramas");
        }

        self.step(Step::Build);
        self.build_game()?;
        (self.emit)(Event::Done {
            runner: self.layout.runner(),
            elf: self.layout.elf(),
            disc: self.layout.disc(),
            memcard: self.layout.memcard(),
        });
        Ok(())
    }

    fn step(&mut self, step: Step) {
        (self.emit)(Event::Step { step });
    }

    fn info(&mut self, message: impl Into<String>) {
        (self.emit)(Event::Info {
            message: message.into(),
        });
    }

    fn warn(&mut self, message: impl Into<String>) {
        (self.emit)(Event::Warning {
            message: message.into(),
        });
    }

    fn translate(&mut self) -> Result<()> {
        let out = self.tool(
            "eerecomp",
            Command::new(self.layout.build().join("eerecomp"))
                .arg(self.layout.elf())
                .arg("--entries")
                .arg(self.layout.entries())
                .arg("--out")
                .arg(self.layout.generated()),
        )?;
        self.info(last_line(&out));
        Ok(())
    }

    /// Configura a árvore do CMake. O alvo `gt4-run` só existe com o C++
    /// gerado, e o CMake não aceita uma biblioteca sem fontes.
    fn configure(&mut self, game: bool) -> Result<()> {
        let game = game || has_units(&self.layout.generated());
        if self.configured.is_some_and(|done| done || !game) {
            return Ok(());
        }
        let generated = if game {
            self.layout.generated()
        } else {
            PathBuf::new()
        };
        let mut cmake = Command::new("cmake");
        cmake
            .arg("-S")
            .arg(&self.config.source)
            .arg("-B")
            .arg(self.layout.build())
            .args(["-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release"])
            .arg(format!("-DGT4_GENERATED={}", generated.display()));
        self.tool("cmake", &mut cmake)?;
        self.configured = Some(game);
        Ok(())
    }

    fn build_game(&mut self) -> Result<()> {
        self.configure(true)?;
        self.ninja(&["gt4-run"])
    }

    /// Roda o Ninja e transforma as linhas `[n/total]` em eventos.
    fn ninja(&mut self, targets: &[&str]) -> Result<()> {
        let name = targets.join("+");
        let log_path = self.layout.logs().join(format!("ninja-{name}.log"));
        let mut log = fs::File::create(&log_path)?;
        let mut child = Command::new("ninja")
            .arg("-C")
            .arg(self.layout.build())
            .args(targets)
            .env("NINJA_STATUS", "[%f/%t] ")
            .stdout(Stdio::piped())
            .stderr(log.try_clone()?)
            .spawn()
            .map_err(|error| missing_tool("ninja", error))?;
        let stdout = child.stdout.take().unwrap();
        let mut last = None;
        let mut total_seen = 0;
        for line in BufReader::new(stdout).lines() {
            let line = line?;
            writeln!(log, "{line}")?;
            if let Some((done, total)) = explore::ninja_progress(&line) {
                total_seen = total;
                // Um evento por ponto percentual basta para uma barra.
                let percent = done as u64 * 100 / total.max(1) as u64;
                if last != Some(percent) {
                    last = Some(percent);
                    (self.emit)(Event::Compile {
                        target: name.clone(),
                        done,
                        total,
                    });
                }
            }
        }
        let status = child.wait()?;
        if !status.success() {
            return Err(Error::Tool {
                tool: "ninja".into(),
                message: format!("{}\n{}", describe(status), tail(&log_path, 30)),
            });
        }
        // O Ninja nem sempre chega a [total/total]: etapas como o re-glob do
        // CMake contam no total sem linha própria.
        if total_seen > 0 && last != Some(100) {
            (self.emit)(Event::Compile {
                target: name,
                done: total_seen,
                total: total_seen,
            });
        }
        Ok(())
    }

    /// Roda uma ferramenta com a saída num log; devolve a saída padrão.
    fn tool(&mut self, name: &str, command: &mut Command) -> Result<String> {
        let log_path = self.layout.logs().join(format!("{name}.log"));
        let output = command
            .output()
            .map_err(|error| missing_tool(name, error))?;
        let mut log = fs::File::create(&log_path)?;
        log.write_all(&output.stdout)?;
        log.write_all(&output.stderr)?;
        if !output.status.success() {
            return Err(Error::Tool {
                tool: name.into(),
                message: format!("{}\n{}", describe(output.status), tail(&log_path, 30)),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn explore(&mut self, serial: &str) -> Result<()> {
        let seed = self.seed_card(serial)?;
        let presses = if self.config.presses.is_empty() {
            explore::default_presses(self.config.frames)
        } else {
            self.config.presses.clone()
        };
        let dir = self.layout.explore();
        let (misses, card, shots, log_path) = (
            dir.join("misses.txt"),
            dir.join("memcard.ps2"),
            dir.join("shots"),
            dir.join("run.log"),
        );
        for round in 1..=self.config.rounds {
            self.build_game()?;
            (self.emit)(Event::RoundStart {
                round,
                rounds: self.config.rounds,
                frames: self.config.frames,
            });

            // Cada rodada parte do mesmo estado: sem faltas, quadros nem save novos.
            remove(&misses)?;
            remove(&card)?;
            if shots.exists() {
                fs::remove_dir_all(&shots)?;
            }
            fs::create_dir_all(&shots)?;
            if let Some(seed) = &seed {
                fs::copy(seed, &card)?;
            }

            let log = fs::File::create(&log_path)?;
            let mut command = Command::new(self.layout.runner());
            command
                .arg(self.layout.elf())
                .arg("--disc")
                .arg(self.layout.disc())
                .arg("--misses")
                .arg(&misses)
                .arg("--memcard")
                .arg(&card)
                .arg("--frames")
                .arg(self.config.frames.to_string())
                .arg("--frames-dir")
                .arg(&shots)
                .args(["--frame-every", "300"])
                .env("PS2_GPU_LOW_POWER", "1")
                .env("PS2_VU_RECORD", self.layout.vu1())
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log);
            for press in &presses {
                command.arg("--press").arg(press);
            }
            let child = command
                .spawn()
                .map_err(|error| missing_tool("gt4-run", error))?;
            // O jogo pode travar sem avançar quadros; o limite é folgado.
            let limit = Duration::from_secs(120 + self.config.frames as u64 / 6);
            let status = wait_with_timeout(child, limit)?;

            let outcome = explore::outcome(&fs::read_to_string(&log_path).unwrap_or_default());
            let reason = outcome.reason.unwrap_or_else(|| match status {
                Some(status) => describe(status),
                None => format!("passou de {} s e foi interrompido", limit.as_secs()),
            });
            let entries = fs::read_to_string(self.layout.entries())?;
            let added =
                explore::new_entries(&entries, &fs::read_to_string(&misses).unwrap_or_default());
            fs::OpenOptions::new()
                .append(true)
                .open(self.layout.entries())?
                .write_all(explore::append_text(&entries, &added).as_bytes())?;
            (self.emit)(Event::RoundEnd {
                round,
                reason,
                frames: outcome.frames,
                added: added.len(),
                vu_programs: count_programs(&self.layout.vu1()),
            });
            if added.is_empty() {
                return Ok(());
            }
            self.translate()?;
        }
        self.warn(format!(
            "a exploração ainda achava funções novas na rodada {}; rode o prep de novo para continuar",
            self.config.rounds
        ));
        Ok(())
    }

    /// O memory card que semeia a exploração. Sem um save do GT4, o roteiro
    /// para na tela de formatar o memory card e não chega à corrida.
    fn seed_card(&mut self, serial: &str) -> Result<Option<PathBuf>> {
        let seed = match &self.config.memcard {
            Some(path) if !path.is_file() => {
                return Err(invalid(format!(
                    "memory card não encontrado: {}",
                    path.display()
                )));
            }
            Some(path) => Some(path.clone()),
            None => Some(self.layout.memcard()).filter(|path| path.is_file()),
        };
        match &seed {
            Some(path) if explore::card_has_save(&fs::read(path)?, serial) => {
                self.info(format!("memory card com save: {}", path.display()));
            }
            Some(path) => self.warn(format!(
                "{} não tem save do {serial}: a exploração deve parar na tela de nome",
                path.display()
            )),
            None => self.warn(format!(
                "sem memory card com save (--memcard ou {}): a exploração não passa da tela \
                 de formatar o memory card nem chega à corrida",
                self.layout.memcard().display()
            )),
        }
        Ok(seed)
    }
}

/// `disc.iso` aponta para o ISO do jogador, sem copiar 4 GB.
fn link_disc(iso: &Path, link: &Path) -> Result<()> {
    let target = fs::canonicalize(iso)?;
    if fs::read_link(link).is_ok_and(|current| current == target) {
        return Ok(());
    }
    remove(link)?;
    std::os::unix::fs::symlink(&target, link)?;
    Ok(())
}

/// Não regrava o ELF igual, para o Ninja não ter o que refazer.
fn write_if_changed(path: &Path, data: &[u8]) -> Result<()> {
    if fs::read(path).is_ok_and(|current| current == data) {
        return Ok(());
    }
    fs::write(path, data)?;
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn has_units(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.path().extension().is_some_and(|ext| ext == "cpp"))
    })
}

fn count_programs(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "bin"))
            .count()
    })
}

fn wait_with_timeout(mut child: Child, limit: Duration) -> Result<Option<ExitStatus>> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if start.elapsed() > limit {
            child.kill()?;
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn describe(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("saiu com código {code}"),
        (None, Some(signal)) => format!("caiu com o sinal {signal}"),
        _ => status.to_string(),
    }
}

fn missing_tool(name: &str, error: std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        let hint = if matches!(name, "cmake" | "ninja") {
            "; instale com `brew install cmake ninja sdl2`"
        } else {
            ""
        };
        Error::Tool {
            tool: name.into(),
            message: format!("não encontrado{hint}"),
        }
    } else {
        error.into()
    }
}

fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .to_string()
}

fn tail(path: &Path, lines: usize) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    let tail = all[all.len().saturating_sub(lines)..].join("\n");
    format!("{tail}\n(log completo em {})", path.display())
}
