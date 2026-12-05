#pragma once

// Interface of eerecomp's C++ generator (implemented in codegen.cpp): CodegenOptions (output folder, unit size, probes and native
// hooks by address) and generate().

#include "analysis.hpp"
#include "elf.hpp"

#include <cstdint>
#include <map>
#include <set>
#include <string>

namespace recomp {

struct CodegenOptions {
    std::string output;
    std::uint32_t unit_bits = 14;
    std::set<std::uint32_t> probes;
    // Address -> name of a native C++ function, `bool gt4::<name>(ps2::Cpu &)`,
    // called before the instruction at that address. It returns true after
    // setting c.pc to leave the translated function (usually to c.r[31]).
    std::map<std::uint32_t, std::string> hooks;
};

void generate(const Image &image, Program &program, const CodegenOptions &options);

}
