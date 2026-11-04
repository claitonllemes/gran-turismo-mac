import { defineConfig } from "vite";

// O Tauri abre o servidor do Vite em `tauri dev` e o `dist/` em `tauri build`.
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { target: "safari16", outDir: "dist" },
});
