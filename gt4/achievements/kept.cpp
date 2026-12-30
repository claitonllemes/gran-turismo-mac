#include "gt4/achievements/kept.hpp"

#include <algorithm>
#include <cerrno>
#include <charconv>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <unistd.h>

namespace gt4::achievements {

namespace {

constexpr std::string_view kHeader = "gt4-achievements 1", kEnd = "end";

std::string_view word(std::string_view &rest) {
    rest.remove_prefix(std::min(rest.find_first_not_of(' '), rest.size()));
    const std::string_view w = rest.substr(0, rest.find(' '));
    rest.remove_prefix(w.size());
    return w;
}

bool is_id(std::string_view s) {
    return !s.empty() && std::ranges::all_of(s, [](char c) { return (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-'; });
}

bool is_date(std::string_view s) {
    if (s.size() != 10) return false;
    for (std::size_t i = 0; i < s.size(); ++i)
        if (i == 4 || i == 7 ? s[i] != '-' : s[i] < '0' || s[i] > '9') return false;
    return true;
}

// The whole file. False when it cannot be read; `missing` when there is none.
bool slurp(const std::string &path, std::string &out, bool &missing) {
    std::FILE *f = std::fopen(path.c_str(), "rb");
    missing = !f && errno == ENOENT;
    if (!f) return false;
    char block[4096];
    for (std::size_t n; (n = std::fread(block, 1, sizeof block, f)) > 0;) out.append(block, n);
    const bool good = !std::ferror(f);
    std::fclose(f);
    return good;
}

// Renames a damaged file to the first free name; an earlier one is never replaced.
bool set_aside(const std::string &path) {
    for (int n = 1; n < 100; ++n) {
        const std::string to = path + ".damaged" + (n == 1 ? "" : "-" + std::to_string(n));
        if (::access(to.c_str(), F_OK) == 0) continue;
        if (std::rename(path.c_str(), to.c_str()) != 0) return false;
        std::fprintf(stderr, "[achievements] %s is damaged: set aside as %s\n", path.c_str(), to.c_str());
        return true;
    }
    return false;
}

}

Kept::Kept(std::string path) : path_(std::move(path)) {
    if (path_.empty()) return;
    std::string text;
    bool missing = false, damaged = false;
    if (!slurp(path_, text, missing)) {
        if (missing) return;
        std::fprintf(stderr, "[achievements] cannot read %s: nothing is written to it\n", path_.c_str());
        path_.clear();
        return;
    }
    read(text, damaged);
    if (!damaged) return;
    if (!set_aside(path_)) {
        std::fprintf(stderr, "[achievements] %s is damaged and cannot be set aside: nothing is written to it\n", path_.c_str());
        path_.clear();
        return;
    }
    changed_ = true;
    save();
}

void Kept::read(std::string_view text, bool &damaged) {
    bool header = false, end = false;
    while (!text.empty()) {
        const std::size_t at = text.find('\n');
        std::string_view line = text.substr(0, at);
        text.remove_prefix(at == text.npos ? text.size() : at + 1);
        if (line.ends_with('\r')) line.remove_suffix(1);
        if (line == kHeader) {
            header = true;
            continue;
        }
        if (line == kEnd) {
            end = true;
            continue;
        }
        if (line.empty() || line.starts_with('#')) continue;
        std::string_view rest = line;
        const std::string_view kind = word(rest), id = word(rest);
        bool good = std::ranges::none_of(line, [](char c) { return static_cast<unsigned char>(c) < 0x20 || c == 0x7F; }) && is_id(kind);
        if (good && kind == "earned") {
            const std::string_view date = word(rest), notice = word(rest);
            good = is_id(id) && is_date(date) && (notice == "new" || notice == "shown");
            if (good && !find(id)) {
                Earned e{.id = std::string(id), .date = std::string(date), .shown = notice == "shown", .editor = false, .rest = {}};
                for (std::string_view w; !(w = word(rest)).empty();)
                    if (w == "editor") e.editor = true;
                    else e.rest.append(" ").append(w);
                earned_.push_back(std::move(e));
            }
        } else if (good && kind == "progress") {
            const std::string_view number = word(rest);
            std::uint32_t n = 0;
            const auto [stop, error] = std::from_chars(number.data(), number.data() + number.size(), n);
            good = is_id(id) && !number.empty() && error == std::errc{} && stop == number.data() + number.size();
            if (good) set_progress(id, n);
        } else if (good) {
            others_.emplace_back(line);
        }
        damaged |= !good;
    }
    damaged |= !header || !end;
    changed_ = false;
}

Earned *Kept::get(std::string_view id) {
    const auto at = std::ranges::find(earned_, id, &Earned::id);
    return at == earned_.end() ? nullptr : &*at;
}

const Earned *Kept::find(std::string_view id) const { return const_cast<Kept *>(this)->get(id); }

std::uint32_t Kept::progress(std::string_view id) const {
    const auto at = std::ranges::find(progress_, id, &std::pair<std::string, std::uint32_t>::first);
    return at == progress_.end() ? 0 : at->second;
}

void Kept::earn(std::string_view id, std::string_view date, bool editor) {
    if (get(id)) return;
    earned_.push_back({.id = std::string(id), .date = std::string(date), .shown = false, .editor = editor, .rest = {}});
    changed_ = true;
}

void Kept::clear_editor(std::string_view id) {
    if (Earned *e = get(id); e && e->editor) e->editor = false, changed_ = true;
}

void Kept::mark_shown(std::string_view id) {
    if (Earned *e = get(id); e && !e->shown) e->shown = changed_ = true;
}

void Kept::set_progress(std::string_view id, std::uint32_t count) {
    const auto at = std::ranges::find(progress_, id, &std::pair<std::string, std::uint32_t>::first);
    if ((at == progress_.end() ? 0 : at->second) == count) return;
    if (at == progress_.end()) progress_.emplace_back(id, count);
    else if (count) at->second = count;
    else progress_.erase(at);
    changed_ = true;
}

void Kept::save() {
    if (!changed_ || path_.empty()) return;
    std::string text(kHeader);
    text += "\n# Written by the game; what each line holds is in gt4/achievements/README.md\n";
    for (const Earned &e : earned_) text += "earned " + e.id + " " + e.date + (e.shown ? " shown" : " new") + (e.editor ? " editor" : "") + e.rest + "\n";
    for (const auto &[id, n] : progress_) text += "progress " + id + " " + std::to_string(n) + "\n";
    for (const std::string &line : others_) text += line + "\n";
    text.append(kEnd).append("\n");
    const std::string partial = path_ + ".partial";
    std::FILE *f = std::fopen(partial.c_str(), "wb");
    bool good = f && std::fwrite(text.data(), 1, text.size(), f) == text.size() && std::fflush(f) == 0 && ::fsync(::fileno(f)) == 0;
    if (f) good &= std::fclose(f) == 0;
    good = good && std::rename(partial.c_str(), path_.c_str()) == 0;
    if (good) changed_ = false;
    else std::fprintf(stderr, "[achievements] cannot write %s: %s\n", path_.c_str(), std::strerror(errno));
}

std::vector<News> update(Kept &kept, Evaluator &evaluator, const Moment &now, std::string_view date) {
    std::vector<News> news;
    std::vector<std::pair<std::string_view, std::uint32_t>> progress;
    bool any = false;
    evaluator.read_edits();
    const auto &all = evaluator.catalogue().achievements;
    // One that reached its target; `editor`: not without what came from the save editor.
    const auto reached = [&](const Achievement &a, bool editor) {
        const bool before = kept.find(a.id) != nullptr;
        if (!before) kept.earn(a.id, date, editor);
        else if (!editor) kept.clear_editor(a.id);
        else return;
        news.push_back({.id = a.id, .editor = editor, .cleared = before});
    };
    for (const Achievement &a : all) {
        if (a.when.kind == Kind::AchievementsEarned) continue;
        const Earned *before = kept.find(a.id);
        const std::uint32_t n = evaluator.progress(a, now);
        if (a.target > 1) {
            any |= n > 0;
            progress.emplace_back(a.id, before || n >= a.target ? 0 : n);
        }
        if (n < a.target || (before && !before->editor)) continue;
        reached(a, evaluator.progress(a, now, Results::Played) < a.target);
    }
    // A career with nothing in it (Arcade before a save is loaded, a new game) does not replace the progress of the one last played.
    if (any)
        for (const auto &[id, n] : progress) kept.set_progress(id, n);
    // The list is the player's, not the career's: its count is right whatever career is in memory.
    for (const Achievement &a : all) {
        if (a.when.kind != Kind::AchievementsEarned) continue;
        std::uint32_t n = 0, played = 0;
        for (const Achievement &other : all) {
            const Earned *e = other.when.kind == Kind::AchievementsEarned ? nullptr : kept.find(other.id);
            n += e != nullptr;
            played += e && !e->editor;
        }
        const Earned *before = kept.find(a.id);
        kept.set_progress(a.id, before || n >= a.target ? 0 : n);
        if (n >= a.target && (!before || before->editor)) reached(a, played < a.target);
    }
    kept.save();
    return news;
}

std::string today() {
    const std::time_t now = std::time(nullptr);
    std::tm t{};
    char text[16];
    localtime_r(&now, &t);
    std::strftime(text, sizeof text, "%Y-%m-%d", &t);
    return text;
}

}
