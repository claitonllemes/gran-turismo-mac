# Gran Turismo 4 para macOS

Gran Turismo 4 nativo no macOS (Apple Silicon) por recompilação estática: o código do jogo é traduzido para C++ e compilado no seu Mac, e o resto do PS2 é reimplementado por um runtime em C++ que desenha com Metal.

> **Em construção.** O plano e o andamento estão no [epic](https://github.com/claitonllemes/gran-turismo-mac/issues/1).

## Você precisa do seu próprio jogo

Este repositório não contém nenhum código ou dado do jogo. Você usa uma imagem ISO do **seu** disco de Gran Turismo 4. O C++ gerado e os builds são traduções do jogo, pertencem aos donos dele e ficam só na sua máquina: nunca publique.

## Para jogar

- Mac com Apple Silicon e macOS 14 ou mais novo
- Xcode Command Line Tools: `xcode-select --install` (o app oferece instalar)
- `Gran Turismo 4.app`, do DMG

O app traz o recompilador, o runtime, o SDL2 e o resto do motor prontos: a preparação traduz o jogo e o compila com o `clang` das Command Line Tools, sem Homebrew nem Rust.

O app é assinado ad hoc, não pela Apple. Na primeira vez o macOS recusa abrir: em **Ajustes do Sistema > Privacidade e Segurança**, clique em **Abrir Mesmo Assim**. Ou, no Terminal:

```bash
xattr -dr com.apple.quarantine "/Applications/Gran Turismo 4.app"
```

## Para desenvolver

- Xcode Command Line Tools
- Homebrew: `brew install cmake ninja`
- Rust: `curl https://sh.rustup.rs -sSf | sh`

O CMake baixa e compila o SDL2, o Ninja e o wgpu-native nas versões fixadas no `CMakeLists.txt`.

## App e DMG

```bash
cargo run --release --manifest-path package/Cargo.toml
```

Compila o kit do motor e o launcher, monta o `Gran Turismo 4.app` (Info.plist, ícone e o kit em `Contents/Resources/kit`), assina ad hoc e monta o `Gran Turismo 4 <versão>.dmg`, tudo em `build/package/`. A versão vem do `launcher/Cargo.toml` e o número do build, da contagem de commits.

## Launcher

```bash
cd launcher && cargo run
```

O launcher, em Rust com o [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) (a interface do Zed, desenhada na GPU com Metal), faz tudo sem linha de comando:

- **Início:** escolhe o ISO, mostra o código e a região do disco, confere as ferramentas (Command Line Tools; no `cargo run`, também CMake e Ninja) e diz se o jogo está pronto ou por que precisa preparar de novo. **Jogar** abre o `gt4-run` e esconde o launcher até o jogo fechar.
- **Preparar:** roda o `prep` como biblioteca, com o progresso de cada etapa e o log.
- **Ajustes:** resolução interna 1x/2x/2.5x/3x, MetalFX, widescreen e tela cheia. O padrão é 2x com MetalFX e widescreen, a maior escala que segura 60 fps nas corridas num M3 Pro (#52).
- **Controles:** cada botão do PS2 numa tecla e num botão do controle.
- **Memory card:** saves do card, backup, importar e exportar no formato do PCSX2.

As configurações ficam em `~/Library/Application Support/GT4/launcher.json`. O `prep` grava um `prep.stamp` no fim da preparação; quando o recompilador, o runtime, o runner ou o ISO mudam (um app novo, por exemplo), o launcher pede para preparar de novo.

## Preparar e jogar pela linha de comando

```bash
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"
```

O `prep` lê o disco, descompacta o `CORE.GT4`, traduz o código para C++, roda o jogo sem janela para achar funções e microprogramas da VU1 que a tradução estática não viu, e compila o `gt4-run`. Tudo fica em `~/Library/Application Support/GT4/` (`--out` muda a pasta). No fim ele mostra o comando para jogar.

O motor vem de um **kit**: `eerecomp`, `vurecomp`, `ninja`, as bibliotecas estáticas do runtime, do runner, dos ganchos do GT4, do SDL2 e do wgpu-native, os cabeçalhos do runtime e as listas de ganchos. A partir do repositório, o `prep` compila o kit com CMake em `engine/` e o instala em `kit/` na pasta de saída; `--kit <pasta>` usa um kit pronto, como o do app. O jogo é compilado por um `build.ninja` que o `prep` escreve em `build/`. `prep kit <pasta>` só compila o kit, em `<pasta>/kit`.

A exploração aperta start e depois X a cada 300 quadros. Com um memory card que tem save do GT4, esse roteiro chega a uma corrida em Nürburgring. O `prep` procura o save em `--memcard`, depois em `~/Library/Application Support/GT4/memcard.ps2` e depois no `save.ps2` que ele mesmo gerou antes. Sem nenhum, a primeira rodada parte de um card vazio, formata, digita o nome e grava o save, e guarda esse card em `save.ps2` para as rodadas e preparações seguintes. O `prep` só usa cópias e nunca altera o seu `memcard.ps2`.

A exploração não passa por todas as pistas e carros. Ao jogar pelo launcher, o `gt4-run` grava o que faltar: funções do EE em `misses.txt` (`--misses`) e microprogramas da VU1 em `vu1/` (`PS2_VU_RECORD`), um arquivo por microprograma novo (cerca de 0,1 ms, uma vez cada). A tela Início mostra quantos foram gravados desde a preparação e o botão **Preparar rápido**, que é o `prep gt4 --quick`: pula a exploração, soma as funções ao `entries.txt`, traduz de novo, roda o `vurecomp` e recompila só o que mudou. A preparação completa também soma o `misses.txt`.

To measure speed with a window, `PS2_SPEED_LOG=1` prints the window title's line (fps, CPU, GPU, thread idle time, RAM and queued audio) to stderr once a second, tagged with the emulated frame. With `--press` the same stretch can be compared across runs.

## Ganchos nativos

Mudanças no jogo são C++ em `gt4/`, não patches de memória: o código do EE já é C++ compilado, e escrever instruções na memória durante o jogo não teria efeito. `gt4/hooks/<código do disco>.txt` lista `endereço instrução nome`, e o `eerecomp --hooks` faz o código traduzido chamar `gt4::<nome>(c)` antes da instrução daquele endereço. O gancho vê os registradores do EE e a memória; devolve `false` para seguir com o jogo ou `true` para sair da função com `c.pc` já posto. Um gancho cuja instrução não bate com o disco (outra versão do jogo) fica de fora com um aviso. Como `gt4/` entra no carimbo, mudar um gancho pede preparar de novo.

- **Widescreen** (`widescreen.cpp`): com `gt4-run --widescreen` (a opção Widescreen do launcher), o GT4 fica no próprio modo 16:9 mesmo com o save em 4:3, então o HUD e os menus usam o layout de 16:9; o texto, que o jogo deixa esticado em 16:9, sai na proporção certa. A câmera 3D tira a razão da projeção do preset de vídeo corrente (4:3 ou 16:9), e o carregamento do save repunha o 4:3 por cima do 16:9; com `--widescreen` o preset 16:9 volta depois do carregamento e, ao gravar, o save recebe de volta o preset que tinha, então a corrida e as telas 3D saem em 16:9 sem mudar o save. Sem `--widescreen` vale a opção de tela do jogo.
- **Metal backend** (`runtime/src/gs/hw/metal.mm`, #57, epic #63): `gt4-run --renderer hw` (or `PS2_GS_RENDERER=hw`) gives the hardware renderer its own `MTLDevice`, queue and `CAMetalLayer`, next to the wgpu compute renderer, which stays the default until #62. For now the pass is clear and display: the CPU rasteriser still draws, the picture goes through a Metal render pass (and MetalFX on the same command buffer with `--upscale metalfx`), and headless `--frames-dir` dumps are read back through it. GS local memory and the vertex ring are shared `MTLBuffer`s waiting for the draw passes (#58); the MSL is compiled at runtime on a worker thread and kept in an `MTLBinaryArchive` under `~/Library/Caches/GT4`. The launcher has no switch for it (`hardware_renderer` in the settings file).
- **Hardware draw path, untextured** (`runtime/src/gs/hw/draw.mm`, #69, epic #63): colour (RGBA8) and Z (Depth32Float, R32Uint for Z32) render targets per (base, width, format) at a scale per axis, GS fixed-point vertices in the shared ring, sprites, lines and points expanded to quads in the vertex shader, pipelines specialised from the GS state with function constants, blending and masks exact through framebuffer fetch. `build/gs-replay <capture> --renderer hw [--hw-scale 2.5|6x5] [--hw-out tsv]` checks every untextured primitive against the CPU renderer at 1x; `--hw-selftest <n> [--hw-seed s]` does the same on random GS state. Textured draws are the next sub-issue of #58.
- **Progressive** (`video.cpp`): GT4's Screen Settings has a Video Output option (Normal, Progressive 480p, HDTV 1080i) that applies only while racing. With `gt4-run --progressive` (the launcher's Progressive option, on by default) races run in 480p even when the save says Normal, so each race frame is a full 640x448 picture instead of two line-doubled 224-line fields. Menus stay 480i, as on a PS2. The save does not change.

`--json` troca o texto por um evento JSON por linha (etapa, andamento da compilação, rodadas de exploração, pronto ou erro).

## Menu no jogo

**Esc** (ou o botão central do controle, o Guide) abre o menu sobre o jogo e pausa a emulação; Esc ou B voltam. Setas e Enter (direcional e A no controle) escolhem:

- **Slot** (1 a 4), **Salvar estado** e **Carregar estado**: estados rápidos em `~/Library/Application Support/GT4/states/slotN.state`, com o `prep.stamp` de quem os gravou ao lado (`slotN.stamp`). Um estado de outra preparação aparece como "de outra preparação" e não carrega, porque o runtime e o código gerado podem ter mudado.
- **Tela cheia** e **Volume** (de 0 a 100%, de 10 em 10).
- **Voltar ao launcher**, que fecha o jogo.

Com o menu aberto o PS2 não recebe nada do teclado nem do controle, e o que estava apertado ao fechar fica mudo até soltar, para o Enter de "Continuar" não virar um Start no jogo. O menu é desenhado pelo passe de blit: o runner monta uma imagem RGBA com fonte de bitmap (`ps2::set_overlay`) e o shader a mistura sobre o quadro. O launcher passa `--states <pasta> --stamp <prep.stamp>`; sem `--states` o salvar e o carregar ficam desligados.

`gt4-run --controls <arquivo>` troca o mapeamento padrão de teclado e controle. Uma linha por entrada, com os nomes do SDL: `key cross Z`, `pad l2 lefttrigger`. Um botão sem linha fica sem mapeamento.

## MetalFX

Com `gt4-run --upscale metalfx` (a opção MetalFX do launcher), o quadro do GS não é esticado pelo shader até a janela: o passe de blit o desenha na resolução interna, com o antialiasing de bordas, e o `MTLFXSpatialScaler` da Apple o amplia para o tamanho da imagem na janela, onde o menu do jogo é desenhado por cima. Bordas e texto ficam mais definidos; detalhe novo só vem de 2x e 3x. Se o MetalFX recusar os tamanhos (a janela menor que a resolução interna, por exemplo), o quadro sai pelo caminho normal.

O MetalFX roda nas texturas do próprio wgpu-native e precisa da fila de comandos dele, para o Metal ordenar o trabalho. O wgpu-native v29 devolve NULL em `wgpuQueueGetNativeMetalCommandQueue`, então o runtime guarda a fila que o wgpu cria durante o `wgpuAdapterRequestDevice` (`runtime/src/gs/gpu/metalfx.mm`).

## Créditos

O recompilador e o runtime vêm do [ps2-web-recomp](https://github.com/snuri00/ps2-web-recomp) de Samir Nuri (MIT). As tabelas VLC do decodificador MPEG vêm do [Play!](https://github.com/jpd002/Play-) (BSD 2-clause).

O app inclui o [SDL2](https://www.libsdl.org) (zlib), o [Ninja](https://ninja-build.org) (Apache 2.0) e o [wgpu-native](https://github.com/gfx-rs/wgpu-native) (MIT); as licenças vão em `Contents/Resources/kit/licenses`.

Gran Turismo e PlayStation são marcas da Sony Interactive Entertainment. Este projeto não é afiliado nem endossado pela Sony ou pela Polyphony Digital.

## Licença

MIT, veja [LICENSE](LICENSE).
