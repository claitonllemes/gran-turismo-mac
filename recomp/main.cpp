// eerecomp's command line (EE/R5900 to C++): reads the ELF, the extra entries, probes and hooks files, runs analyse() and then
// generate(), and prints the --stats summary. The analysis is in analysis.cpp and the code generation in codegen.cpp.

#include "analysis.hpp"
#include "codegen.hpp"
#include "elf.hpp"

#include <cctype>
#include <cstdio>
#include <fstream>
#include <map>
#include <set>
#include <sstream>
#include <string>
#include <vector>

using namespace recomp;

namespace {

// One hexadecimal address per token; '#' starts a comment that runs to the end of the line.
std::vector<std::uint32_t> read_addresses(const std::string &path) {
    std::vector<std::uint32_t> addresses;
    std::ifstream file(path);
    std::string token;
    while (file >> token) {
        if (token[0] == '#') {
            std::getline(file, token);
            continue;
        }
        addresses.push_back(static_cast<std::uint32_t>(std::stoul(token, nullptr, 16)));
    }
    return addresses;
}

// Native hooks, one per line: `<address> <word> <name>`, all hexadecimal but the
// name; '#' starts a comment. <word> is the instruction the game has at that
// address: a hook whose word does not match (another version of the game), or
// that lands on data or a delay slot, is left out with a warning.
std::map<std::uint32_t, std::string> read_hooks(const std::string &path, const Image &image, const Program &program) {
    std::ifstream file(path);
    if (!file) throw std::runtime_error("cannot read " + path);
    std::map<std::uint32_t, std::string> hooks;
    std::string text;
    std::size_t number = 0, skipped = 0;
    while (std::getline(file, text)) {
        ++number;
        if (const auto hash = text.find('#'); hash != std::string::npos) text.resize(hash);
        std::istringstream fields(text);
        std::string address_text, word_text, name;
        if (!(fields >> address_text)) continue;
        if (!(fields >> word_text >> name)) throw std::runtime_error(path + ":" + std::to_string(number) + ": expected <address> <word> <name>");
        for (char ch : name)
            if (!std::isalnum(static_cast<unsigned char>(ch)) && ch != '_') throw std::runtime_error(path + ":" + std::to_string(number) + ": bad hook name " + name);
        const auto address = static_cast<std::uint32_t>(std::stoul(address_text, nullptr, 16));
        const auto word = static_cast<std::uint32_t>(std::stoul(word_text, nullptr, 16));
        const auto found = image.word(address);
        const char *problem = nullptr;
        if (!found || *found != word) problem = "the game has another instruction there";
        else if (!program.is_code(address)) problem = "not code";
        else if (program.is_code(address - 4) && has_delay_slot(decode(*image.word(address - 4), address - 4).op)) problem = "delay slot";
        if (problem) {
            std::printf("hook %s at %08X left out: %s\n", name.c_str(), address, problem);
            ++skipped;
            continue;
        }
        hooks[address] = name;
    }
    std::printf("hooks %zu, left out %zu\n", hooks.size(), skipped);
    return hooks;
}

std::size_t code_size(const Program &program) {
    std::size_t code = 0;
    for (std::uint32_t pc = program.base; pc < program.end; pc += 4) code += program.is_code(pc);
    return code;
}

int usage() {
    std::fprintf(stderr, "usage: eerecomp <elf> [--entries file] [--probes file] [--hooks file] [--out dir] [--stats]\n");
    return 2;
}

}

int main(int argc, char **argv) {
    if (argc < 2) return usage();
    std::string elf_path = argv[1], entries_path, out, probes_path, hooks_path;
    bool stats = false;
    for (int i = 2; i < argc; ++i) {
        const std::string arg = argv[i];
        if (arg == "--entries" && i + 1 < argc) entries_path = argv[++i];
        else if (arg == "--stats") stats = true;
        else if (arg == "--out" && i + 1 < argc) out = argv[++i];
        else if (arg == "--probes" && i + 1 < argc) probes_path = argv[++i];
        else if (arg == "--hooks" && i + 1 < argc) hooks_path = argv[++i];
        else return usage();
    }

    try {
        const Image image = Image::load(elf_path);
        const std::vector<std::uint32_t> entries = entries_path.empty() ? std::vector<std::uint32_t>{} : read_addresses(entries_path);
        Program program = analyse(image, entries);
        std::map<Op, std::size_t> histogram;
        for (std::uint32_t pc = program.base; pc < program.end; pc += 4)
            if (program.is_code(pc)) ++histogram[decode(*image.word(pc), pc).op];
        const std::size_t code = code_size(program);
        std::printf("code %zu instructions (%zu KiB), functions %zu, entries %zu, rejected seeds %zu\n", code, code * 4 / 1024, program.functions.size(), program.entries.size(),
                    program.rejected.size());
        if (stats)
            for (const auto &[op, count] : histogram) std::printf("%10zu %s\n", count, name(op));

        if (!out.empty()) {
            CodegenOptions options;
            options.output = out;
            if (!probes_path.empty())
                for (std::uint32_t a : read_addresses(probes_path)) options.probes.insert(a);
            if (!hooks_path.empty()) options.hooks = read_hooks(hooks_path, image, program);
            generate(image, program, options);
        }
    } catch (const std::exception &error) {
        std::fprintf(stderr, "eerecomp: %s\n", error.what());
        return 1;
    }
    return 0;
}
