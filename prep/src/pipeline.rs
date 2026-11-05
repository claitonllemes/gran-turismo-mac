//! `prep gt4 <ISO>`: do disco do jogador ao `gt4-run` compilado.
//!
//! Tudo vai para uma pasta só, por padrão `~/Library/Application Support/GT4/`:
//!
//! ```text
//! disc.iso       link para o ISO do jogador
//! core.elf       o CORE.GT4 descompactado, que é o que o recompilador lê
//! entries.txt    funções que só a exploração achou (cresce a cada preparação)
//! misses.txt     funções que faltaram ao jogar (`gt4-run --misses`); a
//!                preparação seguinte as soma ao entries.txt e apaga o arquivo
//! memcard.ps2    memory card do jogador (o prep só lê, para semear a exploração)
//! save.ps2       memory card que o prep gera com um save novo quando não há
//!                outro com save; semeia as preparações seguintes
//! generated/     C++ gerado pelo eerecomp e pelo vurecomp
//! vu1/           microprogramas da VU1 gravados na exploração e ao jogar
//!                (`PS2_VU_RECORD`)
//! engine/        árvore do CMake do motor (só com o repositório)
//! kit/           kit do motor instalado dela (só com o repositório; veja `kit`)
//! build/         build.ninja do jogo e o jogo em build/gt4-run
//! explore/       última rodada: log, faltas, memory card e quadros
//! logs/          saída do CMake, do Ninja e dos recompiladores
//! prep.stamp     o que gerou o build, gravado no fim (veja `stamp`)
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
use crate::kit::{self, Engine, Kit};
use crate::stamp::{self, Stamp};
use crate::{Error, Result, invalid};

pub struct Config {
    pub iso: PathBuf,
    /// Pasta de saída.
    pub root: PathBuf,
    /// O repositório ou o kit do app.
    pub engine: Engine,
    /// Memory card para semear a exploração; sem ele, usa `root/memcard.ps2`
    /// ou `root/save.ps2` se tiverem save. Sem nenhum com save, a primeira
    /// rodada cria um num card vazio.
    pub memcard: Option<PathBuf>,
    /// Quadros por rodada de exploração.
    pub frames: u32,
    /// Rodadas de exploração, no máximo.
    pub rounds: u32,
    /// Roteiro de botões (`quadro:botão`); vazio usa o padrão.
    pub presses: Vec<String>,
    /// Sem exploração é a preparação rápida: só traduz o que o jogo gravou
    /// ao jogar e recompila o que mudou.
    pub explore: bool,
}

impl Config {
    pub fn new(iso: impl Into<PathBuf>, root: impl Into<PathBuf>, engine: Engine) -> Config {
        Config {
            iso: iso.into(),
            root: root.into(),
            engine,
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
    /// Onde o `gt4-run` grava as funções que faltaram ao jogar.
    pub fn misses(&self) -> PathBuf {
        self.root.join("misses.txt")
    }
    pub fn memcard(&self) -> PathBuf {
        self.root.join("memcard.ps2")
    }
    pub fn save_card(&self) -> PathBuf {
        self.root.join("save.ps2")
    }
    pub fn generated(&self) -> PathBuf {
        self.root.join("generated")
    }
    pub fn vu1(&self) -> PathBuf {
        self.root.join("vu1")
    }
    pub fn engine(&self) -> PathBuf {
        self.root.join("engine")
    }
    pub fn kit(&self) -> PathBuf {
        self.root.join("kit")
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
    /// O log do launcher e o do jogo.
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    /// A saída de cada ferramenta da preparação (CMake, Ninja, recompiladores).
    pub fn prep_logs(&self) -> PathBuf {
        self.logs().join("prep")
    }
}

/// Começa a pasta `logs/prep/` vazia: sem logs de uma preparação antiga, nem
/// os que ficavam soltos em `logs/` antes da pasta existir.
fn clean_prep_logs(layout: &Layout) -> Result<()> {
    let prep = layout.prep_logs();
    if prep.is_dir() {
        fs::remove_dir_all(&prep)?;
    }
    if let Ok(entries) = fs::read_dir(layout.logs()) {
        for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let ours = name.starts_with("launcher") || name.starts_with("gt4-run");
            if path.is_file() && name.ends_with(".log") && !ours {
                fs::remove_file(&path)?;
            }
        }
    }
    fs::create_dir_all(prep)?;
    Ok(())
}

pub fn run(config: &Config, emit: &mut dyn FnMut(Event)) -> Result<()> {
    let layout = Layout {
        root: config.root.clone(),
    };
    let kit = Kit::new(match &config.engine {
        Engine::Source(_) => layout.kit(),
        Engine::Kit(path) => path.clone(),
    });
    Pipeline {
        config,
        out: Out {
            logs: layout.prep_logs(),
            emit,
        },
        layout,
        kit,
    }
    .run()
}

/// O que o jogo gravou ao jogar e a última preparação ainda não traduziu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    /// Endereços de `misses.txt` que não estão no `entries.txt`.
    pub functions: usize,
    /// Microprogramas em `vu1/` além dos que o carimbo diz terem entrado no
    /// build; zero com um carimbo de antes da contagem.
    pub programs: usize,
}

impl Pending {
    pub fn any(&self) -> bool {
        self.functions + self.programs > 0
    }
}

pub fn pending(root: &Path) -> Pending {
    let layout = Layout {
        root: root.to_path_buf(),
    };
    let read = |path: PathBuf| fs::read_to_string(path).unwrap_or_default();
    let functions = explore::new_entries(&read(layout.entries()), &read(layout.misses())).len();
    let programs = Stamp::read(root)
        .and_then(|stamp| stamp.vu_programs)
        .map_or(0, |built| {
            count_programs(&layout.vu1()).saturating_sub(built)
        });
    Pending {
        functions,
        programs,
    }
}

/// Compila o kit do motor a partir do repositório `source`: a árvore do CMake
/// fica em `root/engine` e o kit em `root/kit`. Só copia o que mudou, para o
/// Ninja do jogo não recompilar à toa.
pub fn build_kit(source: &Path, root: &Path, emit: &mut dyn FnMut(Event)) -> Result<Kit> {
    if !source.join("CMakeLists.txt").is_file() {
        return Err(invalid(crate::tr!(
            "{} não é o repositório do gran-turismo-mac (falta o CMakeLists.txt)",
            "{} is not the gran-turismo-mac repository (no CMakeLists.txt)",
            source.display()
        )));
    }
    let layout = Layout {
        root: root.to_path_buf(),
    };
    fs::create_dir_all(layout.prep_logs())?;
    let mut out = Out {
        logs: layout.prep_logs(),
        emit,
    };
    let engine = layout.engine();
    out.tool(
        "cmake",
        Command::new("cmake")
            .arg("-S")
            .arg(source)
            .arg("-B")
            .arg(&engine)
            .args(["-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release"]),
    )?;
    out.ninja(Path::new("ninja"), &engine, &kit::TARGETS, "kit")?;
    out.tool(
        "cmake-install",
        Command::new("cmake")
            .arg("--install")
            .arg(&engine)
            .args(["--component", "kit", "--prefix"])
            .arg(layout.kit()),
    )?;
    let kit = Kit::new(layout.kit());
    write_if_changed(
        &kit.id_file(),
        format!("{}\n", stamp::sources_hash(source)?).as_bytes(),
    )?;
    kit.check()?;
    Ok(kit)
}

struct Pipeline<'a> {
    config: &'a Config,
    layout: Layout,
    out: Out<'a>,
    kit: Kit,
}

impl Pipeline<'_> {
    fn run(mut self) -> Result<()> {
        if let Engine::Source(source) = &self.config.engine
            && !source.join("CMakeLists.txt").is_file()
        {
            return Err(invalid(crate::tr!(
                "{} não é o repositório do gran-turismo-mac (falta o CMakeLists.txt)",
                "{} is not the gran-turismo-mac repository (no CMakeLists.txt)",
                source.display()
            )));
        }
        for dir in [
            self.layout.root.clone(),
            self.layout.generated(),
            self.layout.explore(),
        ] {
            fs::create_dir_all(dir)?;
        }
        clean_prep_logs(&self.layout)?;
        Stamp::remove(&self.layout.root)?;

        self.step(Step::Disc);
        let image = Image::open(&self.config.iso)?;
        let cnf = SystemCnf::read(&image)?;
        let serial = cnf.serial();
        self.info(format!("{serial}, {}", cnf.region().name()));
        if cnf.region() != Region::NorthAmerica {
            self.warn(crate::i18n::t(
                "só a versão americana (SCUS-97328) foi testada",
                "only the US version (SCUS-97328) has been tested",
            ));
        }
        link_disc(&self.config.iso, &self.layout.disc())?;

        self.step(Step::Core);
        let entry = image.find("CORE.GT4")?.ok_or_else(|| {
            invalid(crate::i18n::t(
                "o disco não tem CORE.GT4: não é o Gran Turismo 4",
                "the disc has no CORE.GT4: not Gran Turismo 4",
            ))
        })?;
        let core = Core::parse(&image.read_file(&entry)?)?;
        write_if_changed(&self.layout.elf(), &core.elf())?;
        self.info(crate::tr!(
            "entrada 0x{:08x}, {} segmentos",
            "entry 0x{:08x}, {} segments",
            core.entry,
            core.segments.len()
        ));
        drop(image);

        self.step(Step::Tools);
        match &self.config.engine {
            Engine::Source(source) => {
                self.kit = build_kit(source, &self.layout.root, self.out.emit)?;
                self.info(crate::tr!(
                    "kit do motor compilado em {}",
                    "engine kit built in {}",
                    self.kit.root.display()
                ));
            }
            Engine::Kit(_) => {
                self.kit.check()?;
                self.info(crate::tr!(
                    "kit do motor: {}",
                    "engine kit: {}",
                    self.kit.root.display()
                ));
            }
        }

        self.step(Step::Translate);
        if !self.layout.entries().exists() {
            fs::write(self.layout.entries(), "")?;
        }
        let played = self.merge_played()?;
        if played > 0 {
            self.info(crate::tr!(
                "{played} funções novas gravadas ao jogar",
                "{played} new functions recorded while playing"
            ));
        }
        self.translate(&serial)?;

        self.step(Step::Explore);
        if self.config.explore {
            self.explore(&serial)?;
        } else {
            self.info(crate::i18n::t(
                "pulada: preparação rápida",
                "skipped: quick preparation",
            ));
        }

        self.step(Step::Vu);
        let recorded = count_programs(&self.layout.vu1());
        if recorded > 0 {
            let out = self.out.tool(
                "vurecomp",
                Command::new(self.kit.vurecomp())
                    .arg(self.layout.vu1())
                    .arg(self.layout.generated()),
            )?;
            self.info(last_line(&out));
        } else {
            self.info(crate::i18n::t(
                "nenhum gravado: o gt4-run interpreta os microprogramas",
                "none recorded: gt4-run interprets the microprograms",
            ));
        }

        self.step(Step::Build);
        self.build_game()?;
        let mut stamp = Stamp::current(&self.config.engine, &self.config.iso, &serial)?;
        stamp.vu_programs = Some(recorded);
        stamp.write(&self.layout.root)?;
        (self.out.emit)(Event::Done {
            runner: self.layout.runner(),
            elf: self.layout.elf(),
            disc: self.layout.disc(),
            memcard: self.layout.memcard(),
        });
        Ok(())
    }

    fn step(&mut self, step: Step) {
        (self.out.emit)(Event::Step { step });
    }

    fn info(&mut self, message: impl Into<String>) {
        (self.out.emit)(Event::Info {
            message: message.into(),
        });
    }

    fn warn(&mut self, message: impl Into<String>) {
        (self.out.emit)(Event::Warning {
            message: message.into(),
        });
    }

    /// Soma ao `entries.txt` as funções que faltaram ao jogar e apaga o
    /// `misses.txt`; devolve quantas eram novas.
    fn merge_played(&mut self) -> Result<usize> {
        let misses = match fs::read_to_string(self.layout.misses()) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let entries = fs::read_to_string(self.layout.entries())?;
        let added = explore::new_entries(&entries, &misses);
        fs::OpenOptions::new()
            .append(true)
            .open(self.layout.entries())?
            .write_all(explore::append_text(&entries, &added).as_bytes())?;
        remove(&self.layout.misses())?;
        Ok(added.len())
    }

    /// Traduz o ELF com as entradas conhecidas e, se o kit tiver, os ganchos
    /// nativos desta versão do jogo.
    fn translate(&mut self, serial: &str) -> Result<()> {
        let mut command = Command::new(self.kit.eerecomp());
        command
            .arg(self.layout.elf())
            .arg("--entries")
            .arg(self.layout.entries())
            .arg("--out")
            .arg(self.layout.generated());
        let hooks = self.kit.hooks(serial);
        if hooks.is_file() {
            command.arg("--hooks").arg(&hooks);
        }
        let out = self.out.tool("eerecomp", &mut command)?;
        for line in out.lines() {
            if let Some(rest) = line.strip_prefix("hooks ") {
                self.info(crate::tr!(
                    "ganchos nativos: {rest}",
                    "native hooks: {rest}"
                ));
            } else if line.starts_with("hook ") {
                self.warn(crate::tr!("gancho nativo {line}", "native hook {line}"));
            }
        }
        self.info(last_line(&out));
        Ok(())
    }

    /// Compila o C++ gerado e liga o `gt4-run` com o kit, pelo `build.ninja`
    /// que o `prep` escreve em `build/`.
    fn build_game(&mut self) -> Result<()> {
        let build = self.layout.build();
        // A pasta `build/` das versões anteriores era uma árvore do CMake.
        if build.join("CMakeCache.txt").exists() {
            fs::remove_dir_all(&build)?;
        }
        fs::create_dir_all(build.join("obj"))?;
        let link = build.join("kit");
        let target = fs::canonicalize(&self.kit.root)?;
        if fs::read_link(&link).ok() != Some(target.clone()) {
            remove(&link)?;
            std::os::unix::fs::symlink(&target, &link)?;
        }
        let units = kit::units(&self.layout.generated())?;
        write_if_changed(
            &build.join("build.ninja"),
            kit::build_ninja(&units).as_bytes(),
        )?;
        self.out
            .ninja(&self.kit.ninja(), &build, &["gt4-run"], "gt4-run")
    }

    fn explore(&mut self, serial: &str) -> Result<()> {
        let mut seed = self.seed_card(serial)?;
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
        // A rodada que grava o save não conta entre as de exploração.
        let rounds = self.config.rounds + u32::from(seed.is_none());
        for round in 1..=rounds {
            self.build_game()?;
            let saving = seed.is_none();
            let (frames, presses) = if saving {
                self.info(crate::i18n::t(
                    "rodada do save: formata um memory card vazio e cria o save do GT4",
                    "save round: formats an empty memory card and creates the GT4 save",
                ));
                (explore::SAVE_FRAMES, explore::save_presses())
            } else {
                (self.config.frames, presses.clone())
            };
            (self.out.emit)(Event::RoundStart {
                round,
                rounds,
                frames,
            });

            // Cada rodada parte do mesmo estado: sem faltas, quadros nem save
            // novos. Sem semente, o card não existe e o jogo o vê vazio.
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
                .arg(frames.to_string())
                .arg("--frames-dir")
                .arg(&shots)
                .args(["--frame-every", if saving { "60" } else { "300" }])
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
            let limit = Duration::from_secs(120 + frames as u64 / 6);
            let status = wait_with_timeout(child, limit)?;

            let outcome = explore::outcome(&fs::read_to_string(&log_path).unwrap_or_default());
            let reason = outcome.reason.unwrap_or_else(|| match status {
                Some(status) => describe(status),
                None => crate::tr!(
                    "passou de {} s e foi interrompido",
                    "ran past {} s and was stopped",
                    limit.as_secs()
                ),
            });
            let entries = fs::read_to_string(self.layout.entries())?;
            let added =
                explore::new_entries(&entries, &fs::read_to_string(&misses).unwrap_or_default());
            fs::OpenOptions::new()
                .append(true)
                .open(self.layout.entries())?
                .write_all(explore::append_text(&entries, &added).as_bytes())?;
            let saved =
                saving && fs::read(&card).is_ok_and(|data| explore::card_has_save(&data, serial));
            if saved {
                // Grava ao lado e renomeia: um card pela metade nunca vira semente.
                let partial = self.layout.root.join("save.ps2.partial");
                fs::copy(&card, &partial)?;
                fs::rename(&partial, self.layout.save_card())?;
                seed = Some(self.layout.save_card());
            }
            (self.out.emit)(Event::RoundEnd {
                round,
                reason,
                frames: outcome.frames,
                added: added.len(),
                vu_programs: count_programs(&self.layout.vu1()),
            });
            if saved {
                self.info(crate::tr!(
                    "save do {serial} criado: {}",
                    "{serial} save created: {}",
                    self.layout.save_card().display()
                ));
            }
            match explore::after_round(saving, saved, added.len()) {
                explore::Next::Translate => self.translate(serial)?,
                explore::Next::Explore => {}
                explore::Next::Stop => return Ok(()),
                explore::Next::NoSave => {
                    self.warn(crate::tr!(
                        "a rodada do save não criou o save do {serial} (quadros em {}): a \
                         exploração não passa da tela de nome nem chega à corrida",
                        "the save round did not create the {serial} save (frames in {}): \
                         exploration cannot get past the name screen to a race",
                        shots.display()
                    ));
                    return Ok(());
                }
            }
        }
        self.warn(crate::tr!(
            "a exploração ainda achava funções novas na rodada {rounds}; rode o prep de novo \
             para continuar",
            "exploration was still finding new functions in round {rounds}; run prep again \
             to continue"
        ));
        Ok(())
    }

    /// O memory card que semeia a exploração: o de `--memcard`, o
    /// `memcard.ps2` do jogador ou o `save.ps2` que o prep gerou antes, o
    /// primeiro que tiver save do GT4. Sem save, o roteiro padrão para na tela
    /// de nome; aí `None` faz a primeira rodada criar um num card vazio. O
    /// card do jogador só é lido: a exploração usa uma cópia.
    fn seed_card(&mut self, serial: &str) -> Result<Option<PathBuf>> {
        let mut candidates = Vec::new();
        match &self.config.memcard {
            Some(path) if !path.is_file() => {
                return Err(invalid(crate::tr!(
                    "memory card não encontrado: {}",
                    "memory card not found: {}",
                    path.display()
                )));
            }
            Some(path) => candidates.push(path.clone()),
            None => candidates.push(self.layout.memcard()),
        }
        candidates.push(self.layout.save_card());
        for path in candidates {
            if !path.is_file() {
                continue;
            }
            if explore::card_has_save(&fs::read(&path)?, serial) {
                self.info(crate::tr!(
                    "memory card com save: {}",
                    "memory card with a save: {}",
                    path.display()
                ));
                return Ok(Some(path));
            }
            self.warn(crate::tr!(
                "{} não tem save do {serial}",
                "{} has no {serial} save",
                path.display()
            ));
        }
        self.info(crate::tr!(
            "sem memory card com save do {serial}: a primeira rodada cria um em {}",
            "no memory card with a {serial} save: the first round creates one in {}",
            self.layout.save_card().display()
        ));
        Ok(None)
    }
}

/// Roda as ferramentas com a saída em `logs/prep/` e o progresso em eventos.
struct Out<'a> {
    logs: PathBuf,
    emit: &'a mut dyn FnMut(Event),
}

impl Out<'_> {
    /// Roda o Ninja em `dir` e transforma as linhas `[n/total]` em eventos.
    fn ninja(&mut self, program: &Path, dir: &Path, targets: &[&str], name: &str) -> Result<()> {
        let log_path = self.logs.join(format!("ninja-{name}.log"));
        let mut log = fs::File::create(&log_path)?;
        let mut child = Command::new(program)
            .arg("-C")
            .arg(dir)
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
                        target: name.into(),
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
                target: name.into(),
                done: total_seen,
                total: total_seen,
            });
        }
        Ok(())
    }

    /// Roda uma ferramenta com a saída num log; devolve a saída padrão.
    fn tool(&mut self, name: &str, command: &mut Command) -> Result<String> {
        let log_path = self.logs.join(format!("{name}.log"));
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
pub(crate) fn write_if_changed(path: &Path, data: &[u8]) -> Result<()> {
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
        (Some(code), _) => crate::tr!("saiu com código {code}", "exited with code {code}"),
        (None, Some(signal)) => {
            crate::tr!("caiu com o sinal {signal}", "crashed with signal {signal}")
        }
        _ => status.to_string(),
    }
}

fn missing_tool(name: &str, error: std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        let hint = if matches!(name, "cmake" | "cmake-install" | "ninja") {
            crate::i18n::t(
                "; instale com `brew install cmake ninja`",
                "; install with `brew install cmake ninja`",
            )
        } else {
            ""
        };
        Error::Tool {
            tool: name.into(),
            message: crate::tr!("não encontrado{hint}", "not found{hint}"),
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
    crate::tr!(
        "{tail}\n(log completo em {})",
        "{tail}\n(full log in {})",
        path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preparation_starts_with_an_empty_prep_log_folder() {
        let root = std::env::temp_dir().join(format!("gt4-prep-logs-{}", std::process::id()));
        let layout = Layout { root: root.clone() };
        fs::create_dir_all(layout.prep_logs()).unwrap();
        for name in [
            "launcher.log",
            "launcher.prev.log",
            "gt4-run.log",
            "cmake.log",
        ] {
            fs::write(layout.logs().join(name), "").unwrap();
        }
        fs::write(layout.prep_logs().join("ninja-old.log"), "").unwrap();
        clean_prep_logs(&layout).unwrap();
        let mut left: Vec<String> = fs::read_dir(layout.logs())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["gt4-run.log", "launcher.log", "launcher.prev.log", "prep"]
        );
        assert_eq!(fs::read_dir(layout.prep_logs()).unwrap().count(), 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
