# Gran Turismo 4 para macOS

Gran Turismo 4 nativo no macOS (Apple Silicon) por recompilação estática: o código do jogo é traduzido para C++ e compilado no seu Mac, e o resto do PS2 é reimplementado por um runtime em C++ que desenha com Metal.

> **Em construção.** O plano e o andamento estão no [epic](https://github.com/claitonllemes/gran-turismo-mac/issues/1).

## Você precisa do seu próprio jogo

Este repositório não contém nenhum código ou dado do jogo. Você usa uma imagem ISO do **seu** disco de Gran Turismo 4. O C++ gerado e os builds são traduções do jogo, pertencem aos donos dele e ficam só na sua máquina: nunca publique.

## Requisitos

- Mac com Apple Silicon
- Xcode Command Line Tools: `xcode-select --install`
- Homebrew: `brew install cmake ninja sdl2`
- Rust: `curl https://sh.rustup.rs -sSf | sh`
- Bun, para o launcher: `curl -fsSL https://bun.sh/install | bash`

## Launcher

```bash
cd launcher && bun install && bun tauri dev
```

O launcher (Tauri 2, Rust + TypeScript) faz tudo sem linha de comando:

- **Início:** escolhe o ISO, mostra o código e a região do disco, confere as ferramentas (Command Line Tools, CMake, Ninja, SDL2) e diz se o jogo está pronto ou por que precisa preparar de novo. **Jogar** abre o `gt4-run` e esconde o launcher até o jogo fechar.
- **Preparar:** roda o `prep` como biblioteca, com o progresso de cada etapa e o log.
- **Ajustes:** resolução interna 1x/2x/3x, widescreen e tela cheia.
- **Controles:** cada botão do PS2 numa tecla e num botão do controle.
- **Memory card:** saves do card, backup, importar e exportar no formato do PCSX2.

As configurações ficam em `~/Library/Application Support/GT4/launcher.json`. O `prep` grava um `prep.stamp` no fim da preparação; quando o recompilador, o runtime, o runner ou o ISO mudam, o launcher pede para preparar de novo.

## Preparar e jogar pela linha de comando

```bash
cargo run --release --manifest-path prep/Cargo.toml -- gt4 "Gran Turismo 4.iso"
```

O `prep` lê o disco, descompacta o `CORE.GT4`, traduz o código para C++, roda o jogo sem janela para achar funções e microprogramas da VU1 que a tradução estática não viu, e compila o `gt4-run`. Tudo fica em `~/Library/Application Support/GT4/` (`--out` muda a pasta). No fim ele mostra o comando para jogar.

A exploração aperta start e depois X a cada 300 quadros. Com um memory card que tem save do GT4, esse roteiro chega a uma corrida em Nürburgring. O `prep` procura o save em `--memcard`, depois em `~/Library/Application Support/GT4/memcard.ps2` e depois no `save.ps2` que ele mesmo gerou antes. Sem nenhum, a primeira rodada parte de um card vazio, formata, digita o nome e grava o save, e guarda esse card em `save.ps2` para as rodadas e preparações seguintes. O `prep` só usa cópias e nunca altera o seu `memcard.ps2`.

`--json` troca o texto por um evento JSON por linha (etapa, andamento da compilação, rodadas de exploração, pronto ou erro).

`gt4-run --controls <arquivo>` troca o mapeamento padrão de teclado e controle. Uma linha por entrada, com os nomes do SDL: `key cross Z`, `pad l2 lefttrigger`. Um botão sem linha fica sem mapeamento.

## Créditos

O recompilador e o runtime vêm do [ps2-web-recomp](https://github.com/snuri00/ps2-web-recomp) de Samir Nuri (MIT). As tabelas VLC do decodificador MPEG vêm do [Play!](https://github.com/jpd002/Play-) (BSD 2-clause).

Gran Turismo e PlayStation são marcas da Sony Interactive Entertainment. Este projeto não é afiliado nem endossado pela Sony ou pela Polyphony Digital.

## Licença

MIT, veja [LICENSE](LICENSE).
