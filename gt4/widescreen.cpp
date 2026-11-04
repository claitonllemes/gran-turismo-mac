// Widescreen do GT4. Com `gt4-run --widescreen`, o jogo entra no próprio modo
// 16:9 (wide_mode), e o texto, que o GT4 deixa esticado em 16:9, sai na
// proporção certa (text_width e text_scale), e o preset de vídeo 16:9 volta
// depois de o jogo carregar as configurações do save (screen_preset), o que
// leva a câmera 3D da corrida a 16:9.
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

// Tabela de presets de vídeo do jogo, 48 bytes por modo, preenchida na
// inicialização: 0 = 4:3, 1 = 16:9, 2 = 4:3 progressivo, 3 = 16:9 progressivo.
constexpr std::uint32_t kPresets = 0x00622E90u;
constexpr std::uint32_t kPresetWords = 11;        // 44 bytes: o que 0x00439108 copia
constexpr std::uint32_t kAppScreen = 0x00622F4Cu; // ponteiro para o objeto da aplicação
constexpr std::uint32_t kScreenObject = 0x38CB0u; // objeto de tela dentro do objeto da aplicação
constexpr std::uint32_t kScreenPreset = 36;       // preset corrente dentro do objeto de tela

// Preset de vídeo que veio do save, guardado para devolvê-lo ao gravar. Num
// card sem save (o primeiro) nada é carregado e não há o que devolver.
std::uint32_t g_saved_preset[kPresetWords];
bool g_have_saved_preset = false;

// Índice (0 a 3) do preset da tabela igual ao de `at`, ou 4 se nenhum for.
std::uint32_t preset_mode(std::uint32_t at) {
    for (std::uint32_t i = 0; i < 4; ++i) {
        bool same = true;
        for (std::uint32_t w = 0; w < kPresetWords; ++w)
            if (ps2::ld32(kPresets + 48 * i + 4 * w) != ps2::ld32(at + 4 * w)) same = false;
        if (same) return i;
    }
    return 4;
}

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

// 0x0043ABE4 vem logo depois de 0x00437608, que na thread 19 copia as
// configurações do save por cima do objeto de tela, inclusive o preset de
// vídeo corrente. A câmera 3D tira a razão da projeção desse preset
// (275 x 0,97 / 205 = 1,3012 em 4:3, 425 x 0,98 / 240 = 1,735 em 16:9), e o
// save traz o 4:3, que desfazia o 16:9 que 0x00439108 pôs na inicialização.
// Com --widescreen o preset 16:9 (interlaçado ou progressivo, como o do save)
// volta, como se a opção de tela do jogo estivesse em 16:9.
bool screen_preset(ps2::Cpu &c) {
    if (!ps2::g_options.widescreen) return false;
    const std::uint32_t dst = c.r[16].w[0] + kScreenObject + kScreenPreset;
    const std::uint32_t found = preset_mode(dst);
    const std::uint32_t mode = found < 4 ? found : 0;
    for (std::uint32_t w = 0; w < kPresetWords; ++w) {
        g_saved_preset[w] = ps2::ld32(dst + 4 * w);
        ps2::st32(dst + 4 * w, ps2::ld32(kPresets + 48 * (mode | 1u) + 4 * w));
    }
    g_have_saved_preset = true;
    return false;
}

// 0x00437580 é o fim da cópia do bloco de configurações (4544 bytes a partir
// de objeto + 8) para o buffer do save, que está em a0 (r4). O preset 16:9
// de cima é do jogo ao vivo, não uma escolha do jogador; no buffer volta o do
// save (o preset fica em buffer + 28), para --widescreen não mudar o save.
// Sem nada carregado (primeiro save de um card vazio), vai o 4:3 da mesma
// variante, interlaçada ou progressiva.
bool screen_save(ps2::Cpu &c) {
    if (!ps2::g_options.widescreen) return false;
    const std::uint32_t screen = ps2::ld32(kAppScreen) + kScreenObject;
    if (c.r[16].w[0] != screen) return false;
    const std::uint32_t out = c.r[4].w[0] + (kScreenPreset - 8);
    if (g_have_saved_preset) {
        for (std::uint32_t w = 0; w < kPresetWords; ++w) ps2::st32(out + 4 * w, g_saved_preset[w]);
    } else {
        const std::uint32_t mode = preset_mode(screen + kScreenPreset);
        if (mode < 4)
            for (std::uint32_t w = 0; w < kPresetWords; ++w) ps2::st32(out + 4 * w, ps2::ld32(kPresets + 48 * (mode & ~1u) + 4 * w));
    }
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
