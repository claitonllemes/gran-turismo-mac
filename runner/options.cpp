#include "options.hpp"

#include "ps2/system.hpp"

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <sstream>

namespace runner {

Options load_options(const std::string &path) {
    Options options;
    std::ifstream in(path);
    std::string line;
    while (std::getline(in, line)) {
        std::istringstream fields(line.substr(0, line.find('#')));
        std::string name, value;
        if (!(fields >> name >> value)) continue;
        if (name == "volume") options.volume = std::clamp(std::atoi(value.c_str()), 0, 100);
        else if (name == "full-triggers") options.full_triggers = value == "on";
        else std::fprintf(stderr, "[options] %s: unknown option \"%s\" left out\n", path.c_str(), name.c_str());
    }
    return options;
}

bool save_options(const std::string &path, const Options &options) {
    const std::string partial = path + ".partial";
    {
        std::ofstream out(partial, std::ios::trunc);
        out << "# Written by gt4-run's in-game menu\n"
            << "volume " << options.volume << "\n"
            << "full-triggers " << (options.full_triggers ? "on" : "off") << "\n";
        if (!out) {
            std::fprintf(stderr, "[options] cannot write %s\n", partial.c_str());
            return false;
        }
    }
    if (std::rename(partial.c_str(), path.c_str()) != 0) {
        std::fprintf(stderr, "[options] cannot replace %s\n", path.c_str());
        return false;
    }
    return true;
}

void apply_options(const Options &options) { ps2::g_gameplay.full_triggers.store(options.full_triggers, std::memory_order_relaxed); }

}
