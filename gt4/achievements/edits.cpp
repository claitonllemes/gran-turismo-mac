#include "gt4/achievements/edits.hpp"

#include <fstream>
#include <iterator>
#include <sstream>

namespace gt4::achievements {

Edits parse_edits(std::string_view text) {
    Edits out;
    std::istringstream lines{std::string(text)};
    for (std::string line; std::getline(lines, line);) {
        std::istringstream words(line);
        std::string kind;
        Edit e{};
        Gift g{};
        words >> kind;
        if (kind == "result" && words >> std::hex >> e.career >> std::dec >> e.unit >> e.was >> e.now && e.was <= 15 && e.now < e.was) out.results.push_back(e);
        if (kind == "car" && words >> std::hex >> g.career >> std::dec >> g.car >> g.paint) out.cars.push_back(g);
    }
    return out;
}

Edits load_edits(const std::string &path) {
    std::ifstream in(path, std::ios::binary);
    return parse_edits(std::string(std::istreambuf_iterator<char>(in), {}));
}

}
