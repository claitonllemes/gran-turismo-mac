// Os comandos do src-tauri e os tipos que eles devolvem.

import { invoke } from "@tauri-apps/api/core";

export type Busy = "idle" | "preparing" | "playing";

export interface Tools {
  clt: boolean;
  /** `null` quando não é preciso: com o kit do app, só as Command Line Tools. */
  cmake: boolean | null;
  ninja: boolean | null;
  brew_command: string;
}

/** De onde vem o motor: o kit dentro do app ou o repositório (`tauri dev`). */
export interface Engine {
  kind: "app" | "source";
  path: string;
}

export interface Controls {
  keys: Record<string, string>;
  pad: Record<string, string>;
}

export interface Settings {
  iso: string | null;
  scale: number;
  widescreen: boolean;
  fullscreen: boolean;
  controls: Controls;
}

export interface Disc {
  path: string;
  serial: string;
  region: string;
  tested: boolean;
}

export interface Status {
  root: string;
  engine: Engine;
  tools: Tools;
  tools_ready: boolean;
  settings: Settings;
  disc: Disc | null;
  disc_error: string | null;
  ready: boolean;
  reason: string | null;
  busy: Busy;
}

export interface Save {
  name: string;
  modified: string;
  kib: number;
}

export interface Card {
  formatted: boolean;
  saves: Save[];
  free_kib: number;
}

export interface CardState {
  path: string;
  exists: boolean;
  card: Card | null;
  error: string | null;
}

export interface Backup {
  path: string;
  name: string;
  saves: number;
}

/** Um evento de `prep gt4 --json`. */
export type PrepEvent =
  | { event: "step"; step: string; label: string; index: number; total: number }
  | { event: "info" | "warning" | "error"; message: string }
  | { event: "compile"; target: string; done: number; total: number }
  | { event: "round_start"; round: number; rounds: number; frames: number }
  | {
      event: "round_end";
      round: number;
      reason: string;
      frames: number | null;
      added: number;
      vu_programs: number;
    }
  | { event: "done"; runner: string; elf: string; disc: string; memcard: string };

export interface GameExit {
  code: number | null;
  reason: string | null;
  seconds: number;
  log: string;
  tail: string;
}

export const api = {
  status: () => invoke<Status>("status"),
  chooseIso: (path: string) => invoke<Status>("choose_iso", { path }),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  defaultControls: () => invoke<Controls>("default_controls"),
  installClt: () => invoke<void>("install_clt"),
  prepare: () => invoke<void>("prepare"),
  play: () => invoke<void>("play"),
  cardStatus: () => invoke<CardState>("card_status"),
  cardBackups: () => invoke<Backup[]>("card_backups"),
  cardBackup: () => invoke<string>("card_backup"),
  cardImport: (path: string) => invoke<string | null>("card_import", { path }),
  cardExport: (path: string) => invoke<void>("card_export", { path }),
};
