#pragma once

// Ganchos nativos do GT4: funções C++ que o código traduzido chama antes de
// uma instrução do jogo. A lista fica em `gt4/hooks/<código do disco>.txt`
// (`endereço instrução nome`) e o `eerecomp --hooks` gera a chamada:
//
//     if (gt4::<nome>(c)) return;
//
// O gancho vê e muda os registradores do EE em `c` e a memória do PS2. Devolve
// false para seguir com a instrução do jogo, ou true depois de pôr em `c.pc`
// onde o jogo continua (em geral `c.r[31].w[0]`, o retorno da função), para
// trocar o resto da função.

#include "ps2/generated.hpp"

namespace gt4 {

bool wide_mode(ps2::Cpu &c);
bool wide_query(ps2::Cpu &c);
bool text_width(ps2::Cpu &c);
bool text_scale(ps2::Cpu &c);
bool screen_preset(ps2::Cpu &c);
bool screen_save(ps2::Cpu &c);
bool race_video(ps2::Cpu &c);

}
