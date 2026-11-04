// Botões do PS2, teclas e entradas do controle com os nomes do SDL, que é o
// que o `gt4-run --controls` lê.

export const PS2_BUTTONS: [id: string, label: string][] = [
  ["up", "Direcional ↑"],
  ["down", "Direcional ↓"],
  ["left", "Direcional ←"],
  ["right", "Direcional →"],
  ["cross", "✕ Cross"],
  ["circle", "○ Circle"],
  ["square", "□ Square"],
  ["triangle", "△ Triangle"],
  ["l1", "L1"],
  ["r1", "R1"],
  ["l2", "L2"],
  ["r2", "R2"],
  ["l3", "L3"],
  ["r3", "R3"],
  ["start", "Start"],
  ["select", "Select"],
];

/** Entradas do controle: nome do SDL e rótulo Xbox / PlayStation. */
export const PAD_INPUTS: [sdl: string, label: string][] = [
  ["a", "A / ✕"],
  ["b", "B / ○"],
  ["x", "X / □"],
  ["y", "Y / △"],
  ["leftshoulder", "LB / L1"],
  ["rightshoulder", "RB / R1"],
  ["lefttrigger", "LT / L2 (gatilho)"],
  ["righttrigger", "RT / R2 (gatilho)"],
  ["leftstick", "Analógico esquerdo (L3)"],
  ["rightstick", "Analógico direito (R3)"],
  ["dpup", "Direcional ↑"],
  ["dpdown", "Direcional ↓"],
  ["dpleft", "Direcional ←"],
  ["dpright", "Direcional →"],
  ["start", "Start / Options"],
  ["back", "Back / Share"],
  ["guide", "Guide / PS"],
  ["touchpad", "Touchpad"],
  ["misc1", "Share / Capture"],
];

/** Índices do mapeamento padrão da Gamepad API → nomes do SDL. */
export const GAMEPAD_STANDARD = [
  "a", "b", "x", "y", "leftshoulder", "rightshoulder", "lefttrigger", "righttrigger",
  "back", "start", "leftstick", "rightstick", "dpup", "dpdown", "dpleft", "dpright", "guide",
];

const NAMED: Record<string, string> = {
  Enter: "Return",
  Backspace: "Backspace",
  Tab: "Tab",
  Space: "Space",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Backquote: "`",
  Comma: ",",
  Period: ".",
  Slash: "/",
  CapsLock: "CapsLock",
  Insert: "Insert",
  Home: "Home",
  PageUp: "PageUp",
  Delete: "Delete",
  End: "End",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  NumpadDivide: "Keypad /",
  NumpadMultiply: "Keypad *",
  NumpadSubtract: "Keypad -",
  NumpadAdd: "Keypad +",
  NumpadEnter: "Keypad Enter",
  NumpadDecimal: "Keypad .",
  ControlLeft: "Left Ctrl",
  ShiftLeft: "Left Shift",
  AltLeft: "Left Alt",
  MetaLeft: "Left GUI",
  ControlRight: "Right Ctrl",
  ShiftRight: "Right Shift",
  AltRight: "Right Alt",
  MetaRight: "Right GUI",
};

/** `KeyboardEvent.code` → nome de scancode do SDL, ou null se não mapeia. */
export function sdlKey(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^Numpad[0-9]$/.test(code)) return `Keypad ${code.slice(6)}`;
  if (/^F([1-9]|1[0-2])$/.test(code) && code !== "F11") return code;
  return NAMED[code] ?? null;
}

const SHOWN: Record<string, string> = {
  Up: "↑",
  Down: "↓",
  Left: "←",
  Right: "→",
  Return: "Return ↵",
  Backspace: "Delete ⌫",
  Space: "Espaço",
  "Left Shift": "⇧ esquerdo",
  "Right Shift": "⇧ direito",
  "Left Ctrl": "⌃ esquerdo",
  "Right Ctrl": "⌃ direito",
  "Left Alt": "⌥ esquerdo",
  "Right Alt": "⌥ direito",
  "Left GUI": "⌘ esquerdo",
  "Right GUI": "⌘ direito",
};

export function keyLabel(name: string | undefined): string {
  if (!name) return "—";
  return SHOWN[name] ?? name;
}
