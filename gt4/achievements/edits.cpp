#include "gt4/achievements/edits.hpp"

#include <fstream>
#include <iterator>
#include <sstream>

namespace gt4::achievements {

std::vector<Edit> parse_edits(std::string_view text) {
    std::vector<Edit> out;
    std::istringstream lines{std::string(text)};
    for (std::string line; std::getline(lines, line);) {
        std::istringstream words(line);
        std::string kind;
        Edit e{};
        if (words >> kind && kind == "result" && words >> std::hex >> e.career >> std::dec >> e.unit >> e.was >> e.now && e.was <= 15 && e.now < e.was) out.push_back(e);
    }
    return out;
}

std::vector<Edit> load_edits(const std::string &path) {
    std::ifstream in(path, std::ios::binary);
    return parse_edits(std::string(std::istreambuf_iterator<char>(in), {}));
}

}
