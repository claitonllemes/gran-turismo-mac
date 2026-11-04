// Widescreen do GT4: com o jogo em 16:9 (Opções, Tela), o texto sai esticado
// na horizontal. Os dois ganchos estreitam o texto na mesma medida.
//
// Os endereços e a correção vêm da pesquisa do Aero_ no patch "Widescreen
// 16:9" do SCUS-97328 no PCSX2/pcsx2_patches; aqui viram C++ chamado pelo
// código traduzido, sem escrever instruções na memória.

#include "gt4/hooks.hpp"

namespace gt4 {

namespace {

// Byte do modo de tela do jogo: diferente de zero em 16:9.
constexpr std::uint32_t kWideMode = 0x006184F0u;

bool wide() { return ps2::ld8(kWideMode) != 0; }

}

// Desenho do texto: f26 acabou de receber a largura do caractere
// (`lwc1 f26, 0x24(s2)` em 0x00492A30). Em 16:9 ela vira 3/4: 640 de 4:3
// ocupam a largura de 16:9.
bool text_width(ps2::Cpu &c) {
    if (wide()) c.f[26] = ps2::fp::mul(c.f[26], 0x3F400000u); // 0.75
    return false;
}

// 0x0044DBC0 recebe a escala do texto (f12, f13), copia o f12 de entrada
// para f2 e multiplica f2 pelo fator horizontal do objeto, que lê em
// `lwc1 f12, 0x18(v0)` (0x0044DBD8). O patch original apaga essa leitura;
// aqui, logo depois dela, f12 volta a ser o de entrada. Em 4:3 nada muda.
bool text_scale(ps2::Cpu &c) {
    if (wide()) c.f[12] = c.f[2];
    return false;
}

}
