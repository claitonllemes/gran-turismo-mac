// The two hooks that put instructions of ours at the end of GT Mode's script as the game reads it (menu_script.hpp): script_block() raises the count, and
// script_instruction() puts each one of ours in the file's buffer when its turn comes. The options are read as the script is, when GT Mode opens and after
// each race; with none on, nothing is added.

#include "gt4/hooks.hpp"
#include "gt4/menu_script.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <cstdio>

namespace gt4 {

namespace {

// gtmode.adc on this disc: its instructions, all but the last one, which ends the file and goes after ours, and its places and stack.
constexpr std::uint32_t kInstructions = 12151, kPlaces = 831, kStack = 641;
// A file object: its buffer, how many bytes are in it and how many were used.
constexpr std::uint32_t kBuffer = 236, kFilled = 240, kUsed = 244, kBufferSize = 2048;

Code g_more(kPlaces);
std::uint32_t g_block = 0; // the block that gets them, while it is read

}

// 0x002F4B9C `jal 0x002F4988`: the count of a block's instructions was read at sp + 16, s5 = the block, with its places at + 36 and its stack at + 40.
bool script_block(ps2::Cpu &c) {
    const bool garage = ps2::g_gameplay.event_garage.load(std::memory_order_relaxed), owned = ps2::g_gameplay.owned_cars.load(std::memory_order_relaxed);
    if (!garage && !owned) return false;
    const std::uint32_t block = c.r[21].w[0], count = c.r[29].w[0] + 16;
    if (ps2::ld32(count) != kInstructions + 1 || ps2::ld32(block + 36) != kPlaces || ps2::ld32(block + 40) != kStack) return false;
    g_more = Code(kPlaces);
    if (garage) add_event_garage(g_more);
    if (owned) add_owned_cars(g_more);
    g_more.finish();
    for (std::uint32_t k = 0; k < g_more.count(); ++k)
        if (const std::size_t size = g_more.instruction(k).size(); size > kBufferSize) { // a function too long for the buffer
            std::fprintf(stderr, "[script] a function of ours takes %zu bytes, more than the game reads at once: none was added\n", size);
            return false;
        }
    ps2::st32(count, kInstructions + g_more.count());
    ps2::st32(block + 36, kPlaces + g_more.places());
    g_block = block;
    return false;
}

// 0x002F4C68 `move a1, s2`: the next instruction of a block is about to be read, s5 = the block, s1 = which one it is, s4 = the file.
bool script_instruction(ps2::Cpu &c) {
    const std::uint32_t which = c.r[17].w[0];
    if (c.r[21].w[0] != g_block || which < kInstructions || which - kInstructions >= g_more.count()) return false;
    const auto next = g_more.instruction(which - kInstructions);
    const std::uint32_t file = ps2::ld32(c.r[20].w[0]), buffer = ps2::ld32(file + kBuffer);
    for (std::uint32_t k = 0; k < next.size(); ++k) ps2::st8(buffer + k, next[k]);
    ps2::st32(file + kFilled, static_cast<std::uint32_t>(next.size()));
    ps2::st32(file + kUsed, 0);
    if (which == kInstructions + g_more.count() - 1) g_block = 0;
    return false;
}

}
