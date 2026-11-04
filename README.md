# Gran Turismo 4 para macOS

Gran Turismo 4 nativo no macOS (Apple Silicon) por recompilação estática: o código do jogo é traduzido para C++ e compilado no seu Mac, e o resto do PS2 é reimplementado por um runtime em C++ que desenha com Metal.

> **Em construção.** O plano e o andamento estão no [epic](https://github.com/claitonllemes/gran-turismo-mac/issues/1).

## Você precisa do seu próprio jogo

Este repositório não contém nenhum código ou dado do jogo. Você usa uma imagem ISO do **seu** disco de Gran Turismo 4. O C++ gerado e os builds são traduções do jogo, pertencem aos donos dele e ficam só na sua máquina: nunca publique.

## Requisitos

- Mac com Apple Silicon
- Xcode Command Line Tools: `xcode-select --install`
- Homebrew: `brew install cmake ninja sdl2`

## Créditos

O recompilador e o runtime vêm do [ps2-web-recomp](https://github.com/snuri00/ps2-web-recomp) de Samir Nuri (MIT). As tabelas VLC do decodificador MPEG vêm do [Play!](https://github.com/jpd002/Play-) (BSD 2-clause).

Gran Turismo e PlayStation são marcas da Sony Interactive Entertainment. Este projeto não é afiliado nem endossado pela Sony ou pela Polyphony Digital.

## Licença

MIT, veja [LICENSE](LICENSE).
