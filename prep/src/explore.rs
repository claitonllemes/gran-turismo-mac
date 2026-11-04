//! Partes do laço de exploração que não rodam nada: o roteiro de botões, a
//! soma das funções que faltaram ao `entries.txt` e a leitura do log do jogo.

use std::collections::BTreeSet;

/// Roteiro padrão: start no quadro 300 e X a cada 300 quadros depois disso.
/// Com um memory card que já tem save do GT4, isso leva de Arcade a uma
/// corrida em Nürburgring em uns 6.000 quadros.
pub fn default_presses(frames: u32) -> Vec<String> {
    let mut presses = vec!["300:start".to_string()];
    presses.extend((600..frames).step_by(300).map(|f| format!("{f}:cross")));
    presses
}

/// Quadros da rodada que grava o save: ele termina por volta do quadro 2.250 e
/// o runtime escreve o card uns 50 quadros depois.
pub const SAVE_FRAMES: u32 = 3000;

/// Roteiro que cria o save do GT4 num memory card vazio (um arquivo que ainda
/// não existe). Os botões ficam 100 a 150 quadros depois de cada tela
/// aparecer, e a ordem importa: um X a mais no teclado digita uma letra, e na
/// tela de formatar o cursor começa em Cancel.
pub fn save_presses() -> Vec<String> {
    [
        // Logo da Sony; com card vazio não pula nada, mas é o mesmo início do
        // roteiro padrão.
        "300:start",
        // "No GT4 game data found ... create game data?": OK.
        "600:cross",
        // Teclado do nome, com o cursor em Enter: esquerda vai para o L,
        // X digita "L", direita volta ao Enter, X confirma.
        "900:left",
        "1000:cross",
        "1100:right",
        "1200:cross",
        // "Do you want to proceed with this name?": OK.
        "1350:cross",
        // "Game data will now be created.": OK.
        "1500:cross",
        // "... will now be created on the memory card in slot 1 ...": OK.
        "1650:cross",
        // "The memory card is currently unformatted. Format?": de Cancel
        // para OK e confirma. Formata, grava e mostra "Save successful".
        "1800:right",
        "1900:cross",
    ]
    .map(String::from)
    .to_vec()
}

/// O que o laço de exploração faz depois de uma rodada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Traduz as funções novas e roda de novo.
    Translate,
    /// A rodada gravou o save: a próxima explora com ele.
    Explore,
    /// Nada de novo: a exploração acabou.
    Stop,
    /// A rodada do save não gravou o save nem achou funções novas.
    NoSave,
}

/// `saving`: a rodada usou o roteiro do save; `saved`: o card saiu com save.
pub fn after_round(saving: bool, saved: bool, added: usize) -> Next {
    match (saving, saved, added) {
        (_, _, 1..) => Next::Translate,
        (true, true, 0) => Next::Explore,
        (true, false, 0) => Next::NoSave,
        (false, _, 0) => Next::Stop,
    }
}

/// Endereços de um arquivo de entradas ou de faltas: um hexadecimal por
/// palavra, `#` comenta até o fim da linha. Palavras inválidas são ignoradas.
pub fn parse_addresses(text: &str) -> BTreeSet<u32> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or(""))
        .flat_map(str::split_whitespace)
        .filter_map(|word| {
            let word = word.trim_start_matches("0x").trim_start_matches("0X");
            u32::from_str_radix(word, 16).ok()
        })
        .collect()
}

/// Endereços em `misses` que ainda não estão em `entries`, em ordem.
pub fn new_entries(entries: &str, misses: &str) -> Vec<u32> {
    let known = parse_addresses(entries);
    parse_addresses(misses)
        .into_iter()
        .filter(|address| !known.contains(address))
        .collect()
}

/// Texto a acrescentar ao `entries.txt` para somar `added`. Começa numa linha
/// nova se o arquivo não terminar com uma.
pub fn append_text(entries: &str, added: &[u32]) -> String {
    let mut text = String::new();
    if !entries.is_empty() && !entries.ends_with('\n') {
        text.push('\n');
    }
    for address in added {
        text.push_str(&format!("{address:x}\n"));
    }
    text
}

/// Como uma rodada terminou, lido do log do `gt4-run`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Primeiro motivo de parada: "frame limit reached", "missing code at ...".
    pub reason: Option<String>,
    /// Quadros que o jogo rodou, da linha `[ee] stopped after N frames`.
    pub frames: Option<u64>,
}

pub fn outcome(log: &str) -> Outcome {
    let mut result = Outcome::default();
    for line in log.lines() {
        if let Some(reason) = line.strip_prefix("[ee] halted: ") {
            result
                .reason
                .get_or_insert_with(|| reason.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("[ee] stopped after ") {
            result.frames = rest.split_whitespace().next().and_then(|n| n.parse().ok());
            if let Some((_, reason)) = rest.split_once(": ") {
                result
                    .reason
                    .get_or_insert_with(|| reason.trim().to_string());
            }
        }
    }
    result
}

/// Andamento de uma linha de status do Ninja: `[12/345] Building CXX ...`.
pub fn ninja_progress(line: &str) -> Option<(u32, u32)> {
    let inner = line.strip_prefix('[')?;
    let (status, _) = inner.split_once(']')?;
    let (done, total) = status.split_once('/')?;
    Some((done.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// Se o memory card tem um save do jogo: as pastas de save do PS2 levam o
/// código do disco no nome (`BASCUS-97328GAMEDATA`).
pub fn card_has_save(card: &[u8], serial: &str) -> bool {
    let serial = serial.as_bytes();
    !serial.is_empty() && card.windows(serial.len()).any(|window| window == serial)
}
