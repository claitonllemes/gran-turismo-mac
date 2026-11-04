// Widescreen do GT4. Com `gt4-run --widescreen`, o jogo entra no próprio modo
// 16:9 (wide_mode), e o texto, que o GT4 deixa esticado em 16:9, sai na
// proporção certa (text_width e text_scale).
//
// A correção do texto vem da pesquisa do Aero_ no patch "Widescreen 16:9" do
// SCUS-97328 no PCSX2/pcsx2_patches; aqui vira C++ chamado pelo código
// traduzido, sem escrever instruções na memória.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"

namespace gt4 {

namespace {

// Byte do modo de tela do jogo: diferente de zero em 16:9.
constexpr std::uint32_t kWideMode = 0x006184F0u;

bool wide() { return ps2::ld8(kWideMode) != 0; }

}

// 0x00439108 copia para a estrutura da tela (a0) o modo de vídeo pedido:
// a1 diferente de zero é 16:9 e a2 é progressivo. É por aqui que passam o
// boot e a opção de tela do jogo, então pedir 16:9 aqui põe o jogo inteiro em
// 16:9 sem mudar o save. Sem --widescreen vale a opção do jogo.
bool wide_mode(ps2::Cpu &c) {
    if (ps2::g_options.widescreen) ps2::set32(c.r[5], 1);
    return false;
}

// 0x004390D0 responde se a estrutura da tela (a0) está em 16:9 (largura /
// altura >= 1,5). O save traz a estrutura pronta e a copia sem passar por
// 0x00439108, então com --widescreen a resposta é sempre sim.
bool wide_query(ps2::Cpu &c) {
    if (!ps2::g_options.widescreen) return false;
    ps2::set32(c.r[2], 1);
    c.pc = c.r[31].w[0];
    return true;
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
