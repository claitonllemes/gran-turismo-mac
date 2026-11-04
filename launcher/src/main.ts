import { listen } from "@tauri-apps/api/event";
import { ask, open, save } from "@tauri-apps/plugin-dialog";

import { api, type Backup, type CardState, type GameExit, type PrepEvent, type Settings, type Status } from "./api";
import { GAMEPAD_STANDARD, keyLabel, PAD_INPUTS, PS2_BUTTONS, sdlKey } from "./buttons";
import { card, code, errorText, h, kib, note } from "./dom";

type Screen = "home" | "prepare" | "settings" | "controls" | "card";
type StepState = "pending" | "running" | "done" | "error";

const SCREENS: [Screen, string][] = [
  ["home", "Início"],
  ["prepare", "Preparar"],
  ["settings", "Ajustes"],
  ["controls", "Controles"],
  ["card", "Memory card"],
];

/** As etapas do `prep`, na ordem de `prep::events::Step`. */
const STEPS: [id: string, label: string][] = [
  ["disc", "Ler o disco"],
  ["core", "Descompactar o CORE.GT4"],
  ["tools", "Kit do motor (recompiladores e runtime)"],
  ["translate", "Traduzir o código do EE para C++"],
  ["explore", "Explorar o jogo sem janela"],
  ["vu", "Traduzir os microprogramas da VU1"],
  ["build", "Compilar o gt4-run"],
];

interface LogLine {
  kind: "info" | "warning" | "error" | "step";
  text: string;
}

const state = {
  screen: "home" as Screen,
  status: null as Status | null,
  error: null as string | null,
  prep: {
    steps: {} as Record<string, { state: StepState; detail: string; progress: number | null }>,
    log: [] as LogLine[],
    started: null as number | null,
    finished: null as { ok: boolean; seconds: number } | null,
  },
  lastExit: null as GameExit | null,
  capturing: null as { button: string; kind: "key" | "pad" } | null,
  captureNote: null as string | null,
  cardState: null as CardState | null,
  backups: [] as Backup[],
  cardMessage: null as string | null,
};

const nav = document.getElementById("nav")!;
const screen = document.getElementById("screen")!;

function go(next: Screen) {
  state.screen = next;
  state.capturing = null;
  state.captureNote = null;
  if (next === "card") void loadCard();
  render();
}

async function refresh() {
  try {
    state.status = await api.status();
  } catch (error) {
    state.error = errorText(error);
  }
  render();
}

/** Roda uma ação; um erro vira a faixa vermelha no topo da tela. */
async function attempt(action: () => Promise<unknown>) {
  state.error = null;
  try {
    await action();
  } catch (error) {
    state.error = errorText(error);
  }
  render();
}

function render() {
  nav.replaceChildren(
    nav.firstElementChild!,
    ...SCREENS.map(([id, label]) =>
      h(
        "button",
        { class: `tab${state.screen === id ? " active" : ""}`, onclick: () => go(id) },
        label,
        id === "prepare" && state.status?.busy === "preparing" ? h("span", { class: "dot" }) : null,
      ),
    ),
  );
  const s = state.status;
  const body = !s
    ? [h("p", { class: "muted" }, "Carregando…")]
    : { home, prepare, settings, controls, card: memoryCard }[state.screen](s);
  const scroller = screen.querySelector(".log");
  const atBottom = !scroller || scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 8;
  screen.replaceChildren(...(state.error ? [note("error", state.error)] : []), ...body);
  const log = screen.querySelector(".log");
  if (log && atBottom) log.scrollTop = log.scrollHeight;
}

// ---------- Início ----------

function home(s: Status): HTMLElement[] {
  const out: HTMLElement[] = [];
  if (!s.tools_ready) out.push(toolsCard(s));

  const disc = s.disc;
  out.push(
    card(
      "Disco",
      disc
        ? h(
            "div",
            { class: "disc" },
            h("div", { class: "serial" }, disc.serial),
            h("div", null, h("div", null, disc.region), h("div", { class: "muted path" }, disc.path)),
          )
        : h("p", { class: "muted" }, "Escolha a imagem ISO do seu disco de Gran Turismo 4."),
      s.disc_error ? note("error", s.disc_error) : null,
      disc && !disc.tested ? note("warn", "Só a versão americana (SCUS-97328) foi testada.") : null,
      h(
        "div",
        { class: "row" },
        h("button", { onclick: chooseIso, disabled: s.busy !== "idle" }, disc ? "Trocar ISO…" : "Escolher ISO…"),
      ),
    ),
  );

  if (disc) {
    const exit = state.lastExit;
    out.push(
      card(
        "Jogo",
        s.busy === "preparing"
          ? note("info", "Preparando… acompanhe na tela Preparar.")
          : s.busy === "playing"
            ? note("info", "O jogo está aberto. O launcher volta quando você fechar a janela do jogo.")
            : s.ready
              ? note("ok", "Pronto para jogar.")
              : note("warn", `Precisa preparar: ${s.reason ?? "motivo desconhecido"}.`),
        exit && s.busy === "idle" ? exitNote(exit) : null,
        h(
          "div",
          { class: "row" },
          h(
            "button",
            { class: "primary big", disabled: !s.ready || s.busy !== "idle", onclick: () => attempt(api.play).then(refresh) },
            "Jogar",
          ),
          !s.ready || s.busy === "preparing"
            ? h(
                "button",
                { disabled: s.busy !== "idle" || !s.tools_ready, onclick: startPrepare },
                s.reason && s.reason !== "o jogo ainda não foi preparado" ? "Preparar de novo" : "Preparar",
              )
            : null,
        ),
        h(
          "p",
          { class: "muted small" },
          `${s.settings.scale}x · ${s.settings.widescreen ? "widescreen" : "4:3"} · ${s.settings.fullscreen ? "tela cheia" : "janela"} · Esc abre o menu no jogo, F11 alterna a tela cheia`,
        ),
      ),
    );
  }
  out.push(
    h(
      "p",
      { class: "muted small" },
      s.engine.kind === "app" ? "Motor do app" : "Motor do repositório: ",
      s.engine.kind === "app" ? null : h("span", { class: "path" }, s.engine.path),
    ),
  );
  return out;
}

function exitNote(exit: GameExit): HTMLElement {
  const played = duration(exit.seconds);
  const normal = exit.reason === "window closed" && exit.code === 0;
  if (normal) return note("info", `Sessão anterior: ${played} de jogo.`);
  return note(
    "warn",
    `O jogo parou depois de ${played}: ${exit.reason ?? `código ${exit.code ?? "?"}`}.`,
    h("details", null, h("summary", null, "Últimas linhas do log"), h("pre", null, exit.tail), h("p", { class: "muted path" }, exit.log)),
  );
}

function toolsCard(s: Status): HTMLElement {
  const t = s.tools;
  const item = (ok: boolean, name: string) => h("li", { class: ok ? "ok" : "missing" }, ok ? "✓ " : "✗ ", name);
  return card(
    "Ferramentas",
    h("p", null, "A preparação compila o jogo no seu Mac e precisa destas ferramentas:"),
    h(
      "ul",
      { class: "tools" },
      item(t.clt, "Xcode Command Line Tools (clang)"),
      t.cmake === null ? null : item(t.cmake, "CMake"),
      t.ninja === null ? null : item(t.ninja, "Ninja"),
    ),
    !t.clt
      ? h(
          "div",
          { class: "row" },
          h("button", { class: "primary", onclick: () => attempt(api.installClt) }, "Instalar as Command Line Tools"),
          h("span", { class: "muted small" }, "Abre o instalador do macOS. Depois clique em Verificar de novo."),
        )
      : null,
    t.brew_command
      ? h(
          "p",
          null,
          "Com o Homebrew (brew.sh), rode no Terminal: ",
          code(t.brew_command),
        )
      : null,
    h("div", { class: "row" }, h("button", { onclick: refresh }, "Verificar de novo")),
  );
}

async function chooseIso() {
  const path = await open({ multiple: false, directory: false, filters: [{ name: "Imagem de disco", extensions: ["iso"] }] });
  if (typeof path !== "string") return;
  await attempt(async () => {
    state.status = await api.chooseIso(path);
    state.lastExit = null;
  });
}

async function startPrepare() {
  await attempt(async () => {
    state.prep = { steps: {}, log: [], started: Date.now(), finished: null };
    await api.prepare();
    state.screen = "prepare";
    await refresh();
  });
}

// ---------- Preparar ----------

function prepare(s: Status): HTMLElement[] {
  const p = state.prep;
  const running = s.busy === "preparing";
  const steps = h(
    "ol",
    { class: "steps" },
    STEPS.map(([id, label]) => {
      const step = p.steps[id] ?? { state: "pending", detail: "", progress: null };
      return h(
        "li",
        { class: step.state },
        h("span", { class: "mark" }, { pending: "", running: "", done: "✓", error: "✗" }[step.state]),
        h(
          "div",
          { class: "grow" },
          h("div", null, label),
          step.detail ? h("div", { class: "muted small" }, step.detail) : null,
          step.progress !== null && step.state === "running"
            ? h("div", { class: "bar" }, h("div", { style: `width:${Math.round(step.progress * 100)}%` }))
            : null,
        ),
      );
    }),
  );
  const header = running
    ? note("info", "Preparando. Do zero leva uns 3 minutos num M3 Pro; a exploração roda o jogo sem janela.")
    : p.finished
      ? p.finished.ok
        ? note("ok", `Pronto em ${duration(p.finished.seconds)}. Volte ao Início para jogar.`)
        : note("error", "A preparação falhou. O motivo está no log abaixo.")
      : s.ready
        ? note("ok", "O jogo já está preparado.")
        : note("warn", s.reason ? `Precisa preparar: ${s.reason}.` : "Escolha o ISO no Início.");
  return [
    card(
      "Preparação",
      header,
      h(
        "div",
        { class: "row" },
        h(
          "button",
          { class: "primary", disabled: running || !s.disc || !s.tools_ready || s.busy !== "idle", onclick: startPrepare },
          s.ready ? "Preparar de novo" : "Preparar",
        ),
        h("span", { class: "muted small path" }, s.root),
      ),
      steps,
    ),
    card(
      "Log",
      h(
        "div",
        { class: "log" },
        p.log.length ? p.log.map((line) => h("div", { class: line.kind }, line.text)) : h("div", { class: "muted" }, "Nada ainda."),
      ),
    ),
  ];
}

function duration(seconds: number): string {
  return seconds >= 60 ? `${Math.floor(seconds / 60)} min ${seconds % 60} s` : `${seconds} s`;
}

function onPrep(e: PrepEvent) {
  const p = state.prep;
  if (p.started === null) p.started = Date.now();
  const running = () => Object.entries(p.steps).find(([, step]) => step.state === "running");
  const log = (kind: LogLine["kind"], text: string) => {
    p.log.push({ kind, text });
    if (p.log.length > 800) p.log.splice(0, p.log.length - 800);
  };
  switch (e.event) {
    case "step": {
      const current = running();
      if (current) current[1].state = "done";
      p.steps[e.step] = { state: "running", detail: "", progress: null };
      log("step", `[${e.index}/${e.total}] ${e.label}`);
      break;
    }
    case "compile": {
      const current = running();
      if (current) {
        current[1].detail = `${e.target}: ${e.done} de ${e.total}`;
        current[1].progress = e.total ? e.done / e.total : null;
      }
      break;
    }
    case "round_start": {
      const current = running();
      if (current) {
        current[1].detail = `rodada ${e.round} de até ${e.rounds}, ${e.frames} quadros`;
        current[1].progress = null;
      }
      log("info", `rodada ${e.round}/${e.rounds}: ${e.frames} quadros…`);
      break;
    }
    case "round_end":
      log(
        "info",
        `rodada ${e.round}: ${e.reason}${e.frames !== null ? ` após ${e.frames} quadros` : ""}; ${e.added} funções novas, ${e.vu_programs} microprogramas da VU1`,
      );
      break;
    case "info":
      log("info", e.message);
      break;
    case "warning":
      log("warning", `aviso: ${e.message}`);
      break;
    case "error": {
      const current = running();
      if (current) current[1].state = "error";
      log("error", e.message);
      break;
    }
    case "done":
      for (const [id] of STEPS) p.steps[id] = { state: "done", detail: p.steps[id]?.detail ?? "", progress: null };
      log("info", "Pronto.");
      break;
  }
  if (state.screen === "prepare" || e.event === "step") render();
}

// ---------- Ajustes ----------

async function changeSettings(change: (settings: Settings) => void) {
  const s = state.status!;
  const next: Settings = structuredClone(s.settings);
  change(next);
  await attempt(async () => {
    s.settings = await api.saveSettings(next);
  });
}

function settings(s: Status): HTMLElement[] {
  const toggle = (label: string, hint: string, value: boolean, set: (settings: Settings, value: boolean) => void) =>
    h(
      "label",
      { class: "toggle" },
      h("input", {
        type: "checkbox",
        checked: value,
        onchange: (e: Event) => changeSettings((st) => set(st, (e.target as HTMLInputElement).checked)),
      }),
      h("div", null, h("div", null, label), h("div", { class: "muted small" }, hint)),
    );
  return [
    card(
      "Resolução interna",
      h(
        "div",
        { class: "segmented" },
        [1, 2, 3].map((scale) =>
          h(
            "button",
            { class: s.settings.scale === scale ? "active" : "", onclick: () => changeSettings((st) => (st.scale = scale)) },
            `${scale}x`,
            h("small", null, `${640 * scale}×${448 * scale}`),
          ),
        ),
      ),
      h("p", { class: "muted small" }, "1x é a resolução do PS2 e roda a 60 fps. 2x e 3x deixam a imagem mais nítida e pesam mais na GPU."),
    ),
    card(
      "Tela",
      toggle("Widescreen", "Janela e imagem em 16:9. Escolha também 16:9 nas opções do GT4 para o jogo desenhar em widescreen.", s.settings.widescreen, (st, v) => (st.widescreen = v)),
      toggle("Tela cheia", "Abre o jogo em tela cheia. F11 alterna durante o jogo, e o menu (Esc) também.", s.settings.fullscreen, (st, v) => (st.fullscreen = v)),
    ),
    h("p", { class: "muted small" }, "Os ajustes valem na próxima vez que você abrir o jogo."),
  ];
}

// ---------- Controles ----------

function controls(s: Status): HTMLElement[] {
  const c = s.settings.controls;
  const capturing = state.capturing;
  const gamepadApi = typeof navigator.getGamepads === "function";
  const rows = PS2_BUTTONS.map(([id, label]) => {
    const key = c.keys[id];
    const pad = c.pad[id] ?? "";
    const waitingKey = capturing?.button === id && capturing.kind === "key";
    const waitingPad = capturing?.button === id && capturing.kind === "pad";
    return h(
      "tr",
      null,
      h("td", null, label),
      h(
        "td",
        null,
        h(
          "button",
          { class: `key${waitingKey ? " waiting" : ""}`, onclick: () => capture(id, "key") },
          waitingKey ? "Aperte uma tecla…" : keyLabel(key),
        ),
        key ? h("button", { class: "clear", title: "Sem tecla", onclick: () => bind("key", id, "") }, "×") : null,
      ),
      h(
        "td",
        null,
        h(
          "select",
          { onchange: (e: Event) => bind("pad", id, (e.target as HTMLSelectElement).value) },
          h("option", { value: "", selected: !pad }, "—"),
          PAD_INPUTS.map(([sdl, name]) => h("option", { value: sdl, selected: pad === sdl }, name)),
        ),
        gamepadApi
          ? h(
              "button",
              { class: `clear${waitingPad ? " waiting" : ""}`, title: "Apertar no controle", onclick: () => capture(id, "pad") },
              waitingPad ? "…" : "🎮",
            )
          : null,
      ),
    );
  });
  return [
    card(
      "Controles",
      h(
        "p",
        { class: "muted small" },
        "O teclado e o primeiro controle comandam o jogador 1; um segundo controle vira o jogador 2. O direcional no teclado também move o analógico esquerdo, que é o que o GT4 usa para virar.",
      ),
      state.captureNote ? note("info", state.captureNote) : null,
      h("table", { class: "controls" }, h("thead", null, h("tr", null, h("th", null, "PS2"), h("th", null, "Teclado"), h("th", null, "Controle"))), h("tbody", null, rows)),
      h(
        "div",
        { class: "row" },
        h(
          "button",
          {
            onclick: async () => {
              const defaults = await api.defaultControls();
              await changeSettings((st) => (st.controls = defaults));
            },
          },
          "Voltar ao padrão",
        ),
      ),
    ),
  ];
}

/** Liga um botão do PS2 a uma tecla ou entrada; tira a mesma de outro botão. */
async function bind(kind: "key" | "pad", button: string, name: string) {
  state.capturing = null;
  state.captureNote = null;
  await changeSettings((st) => {
    const map = kind === "key" ? st.controls.keys : st.controls.pad;
    if (name) {
      for (const [other, current] of Object.entries(map)) {
        if (other !== button && current.toLowerCase() === name.toLowerCase()) {
          delete map[other];
          const label = PS2_BUTTONS.find(([id]) => id === other)?.[1] ?? other;
          state.captureNote = `${kind === "key" ? keyLabel(name) : name} saiu de ${label}.`;
        }
      }
      map[button] = name;
    } else {
      delete map[button];
    }
  });
}

function capture(button: string, kind: "key" | "pad") {
  if (state.capturing?.button === button && state.capturing.kind === kind) {
    state.capturing = null;
    render();
    return;
  }
  state.capturing = { button, kind };
  state.captureNote = kind === "key" ? "Esc cancela. F11 fica para a tela cheia." : "Aperte um botão no controle.";
  render();
  if (kind === "pad") void capturePad(button);
}

async function capturePad(button: string) {
  const pressed = () =>
    navigator
      .getGamepads()
      .filter((pad): pad is Gamepad => !!pad && pad.mapping === "standard")
      .flatMap((pad) => pad.buttons.map((b, i) => (b.pressed ? i : -1)))
      .filter((i) => i >= 0 && i < GAMEPAD_STANDARD.length);
  const held = new Set(pressed());
  const deadline = Date.now() + 10_000;
  while (state.capturing?.button === button && state.capturing.kind === "pad") {
    const fresh = pressed().find((i) => !held.has(i));
    if (fresh !== undefined) return bind("pad", button, GAMEPAD_STANDARD[fresh]);
    if (Date.now() > deadline) {
      state.capturing = null;
      state.captureNote = "Nenhum botão do controle chegou. Escolha na lista.";
      return render();
    }
    await new Promise((resolve) => setTimeout(resolve, 30));
  }
}

window.addEventListener("keydown", (e) => {
  const c = state.capturing;
  if (!c || c.kind !== "key") return;
  e.preventDefault();
  if (e.code === "Escape") {
    state.capturing = null;
    state.captureNote = null;
    return render();
  }
  const name = sdlKey(e.code);
  if (!name) {
    state.captureNote = `A tecla ${e.code} não pode ser usada. Escolha outra.`;
    return render();
  }
  void bind("key", c.button, name);
});

// ---------- Memory card ----------

async function loadCard() {
  try {
    [state.cardState, state.backups] = await Promise.all([api.cardStatus(), api.cardBackups()]);
  } catch (error) {
    state.error = errorText(error);
  }
  render();
}

function memoryCard(s: Status): HTMLElement[] {
  const c = state.cardState;
  const playing = s.busy === "playing";
  const content = !c
    ? h("p", { class: "muted" }, "Lendo…")
    : !c.exists
      ? note("info", "Ainda não há memory card. O jogo cria um quando você salvar, ou importe um do PCSX2.")
      : c.error
        ? note("error", c.error)
        : !c.card!.formatted
          ? note("warn", "O card não está formatado. O GT4 oferece formatar quando você salvar.")
          : c.card!.saves.length
            ? h(
                "table",
                { class: "saves" },
                h("thead", null, h("tr", null, h("th", null, "Save"), h("th", null, "Gravado em"), h("th", null, "Tamanho"))),
                h(
                  "tbody",
                  null,
                  c.card!.saves.map((save) =>
                    h(
                      "tr",
                      null,
                      h("td", null, save.name, save.name.includes("SCUS-97328") || save.name.includes("SCES-51719") ? h("span", { class: "badge" }, "GT4") : null),
                      h("td", null, new Date(save.modified).toLocaleString("pt-BR", { dateStyle: "short", timeStyle: "short" })),
                      h("td", null, kib(save.kib)),
                    ),
                  ),
                ),
              )
            : note("info", "O card está formatado e vazio.");
  return [
    card(
      "Memory card (slot 1)",
      state.cardMessage ? note("ok", state.cardMessage) : null,
      content,
      c?.card?.formatted ? h("p", { class: "muted small" }, `${kib(c.card.free_kib)} livres de 8 MiB.`) : null,
      c ? h("p", { class: "muted small path" }, c.path) : null,
      h(
        "div",
        { class: "row" },
        h("button", { disabled: !c?.exists, onclick: () => cardAction(async () => `Backup salvo: ${await api.cardBackup()}`) }, "Fazer backup"),
        h("button", { disabled: playing, onclick: importCard }, "Importar do PCSX2…"),
        h("button", { disabled: !c?.exists, onclick: exportCard }, "Exportar…"),
      ),
      playing ? note("info", "Feche o jogo para importar ou restaurar um card.") : null,
      h("p", { class: "muted small" }, "O formato é o do PCSX2 (.ps2 de 8 MiB com ECC). Importar ou restaurar faz um backup do card atual antes."),
    ),
    card(
      "Backups",
      state.backups.length
        ? h(
            "table",
            { class: "saves" },
            h(
              "tbody",
              null,
              state.backups.map((backup) =>
                h(
                  "tr",
                  null,
                  h("td", null, backup.name),
                  h("td", { class: "muted" }, `${backup.saves} ${backup.saves === 1 ? "save" : "saves"}`),
                  h("td", null, h("button", { disabled: playing, onclick: () => restore(backup) }, "Restaurar")),
                ),
              ),
            ),
          )
        : h("p", { class: "muted" }, "Nenhum backup ainda."),
    ),
  ];
}

async function cardAction(action: () => Promise<string>) {
  state.cardMessage = null;
  await attempt(async () => {
    state.cardMessage = await action();
  });
  await loadCard();
}

async function importCard() {
  const path = await open({ multiple: false, directory: false, filters: [{ name: "Memory card do PCSX2", extensions: ["ps2"] }] });
  if (typeof path !== "string") return;
  await cardAction(async () => {
    const backup = await api.cardImport(path);
    return backup ? `Card importado. O anterior ficou em ${backup}.` : "Card importado.";
  });
}

async function exportCard() {
  const path = await save({ defaultPath: "Gran Turismo 4.ps2", filters: [{ name: "Memory card do PCSX2", extensions: ["ps2"] }] });
  if (!path) return;
  await cardAction(async () => {
    await api.cardExport(path);
    return `Card exportado para ${path}.`;
  });
}

async function restore(backup: Backup) {
  const yes = await ask(`Trocar o memory card atual por ${backup.name}? O atual vira um backup antes.`, {
    title: "Restaurar backup",
    kind: "warning",
    okLabel: "Restaurar",
    cancelLabel: "Cancelar",
  });
  if (!yes) return;
  await cardAction(async () => {
    await api.cardImport(backup.path);
    return `${backup.name} restaurado.`;
  });
}

// ---------- Eventos do src-tauri ----------

void listen<PrepEvent>("prep", (e) => onPrep(e.payload));
void listen<{ ok: boolean; seconds: number }>("prep-finished", (e) => {
  state.prep.finished = e.payload;
  void refresh();
});
void listen<GameExit>("game-exited", (e) => {
  state.lastExit = e.payload;
  state.screen = "home";
  void refresh();
  void loadCard();
});

render();
void refresh();
