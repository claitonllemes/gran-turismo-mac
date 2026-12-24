#include "achievements.hpp"

#include "gt4/achievements/notices.hpp"

#include <SDL.h>

#include <algorithm>
#include <cstdio>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace menu::achievements {

namespace {

namespace game = gt4::achievements;

constexpr Uint32 kShownMs = 5000, kBetweenMs = 300;  // the gap tells two notices apart: nothing moves
// How long the way must be free before a notice shows. A state loaded inside a race earns what it proves some frames before the race is known to show.
constexpr Uint32 kFreeMs = 1000;

bool g_on = true, g_pt = false;
std::function<void()> g_chime;
std::optional<game::Notice> g_notice;  // taken from the queue; stays while a race or the menu hides it
bool g_visible = false;
Uint32 g_at = 0;     // when the visible one goes, or when the next one may come
bool g_due = false;  // one waits and the way is free since g_free
Uint32 g_free = 0;
std::vector<game::Entry> g_list;

std::string t(const char *pt, const char *en) { return g_pt ? pt : en; }

std::string name(const game::Achievement &a) { return std::string(g_pt ? a.pt : a.en); }

std::string level(game::Level l) {
    switch (l) {
    case game::Level::Bronze: return "Bronze";
    case game::Level::Silver: return t("Prata", "Silver");
    case game::Level::Gold: return t("Ouro", "Gold");
    default: return "Legendary";  // a name, the same in both languages, as in the launcher
    }
}

// The same word inside a sentence.
std::string level_inside(game::Level l) {
    switch (l) {
    case game::Level::Bronze: return "bronze";
    case game::Level::Silver: return t("prata", "silver");
    case game::Level::Gold: return t("ouro", "gold");
    default: return "Legendary";
    }
}

// "a", "a e b", "a, b e c".
std::string join(const std::vector<std::string> &words) {
    std::string out;
    for (std::size_t i = 0; i < words.size(); ++i) out += (i == 0 ? "" : i + 1 == words.size() ? t(" e ", " and ") : ", ") + words[i];
    return out;
}

// The levels in a summary, the highest first: "1 de ouro, 4 de prata e 7 de bronze".
std::string count_levels(const std::vector<const game::Achievement *> &of) {
    std::vector<std::string> words;
    for (const game::Level l : {game::Level::Legendary, game::Level::Gold, game::Level::Silver, game::Level::Bronze}) {
        const auto n = std::count_if(of.begin(), of.end(), [&](const game::Achievement *a) { return a->level == l; });
        if (n) words.push_back(std::to_string(n) + (l == game::Level::Legendary ? " " : t(" de ", " ")) + level_inside(l));
    }
    return join(words);
}

// The numbers, the progress and the dates read as on the launcher's page (launcher/src/screens/achievements.rs): "1.234 de 5.000 km", "37%", "23 dez 2026".
std::string thousands(std::uint32_t value) {
    std::string out = std::to_string(value);
    for (int at = static_cast<int>(out.size()) - 3; at > 0; at -= 3) out.insert(static_cast<std::size_t>(at), g_pt ? "." : ",");
    return out;
}

std::string progress(const game::Achievement &a, std::uint32_t count) {
    if (a.when.kind == game::Kind::GamePercent) return thousands(count) + "%";
    return thousands(count) + t(" de ", " of ") + thousands(a.target) + (a.when.kind == game::Kind::ASpecKm ? " km" : "");
}

std::string date(const std::string &iso) {
    static const char *const kPt[] = {"jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"};
    static const char *const kEn[] = {"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"};
    int year = 0, month = 0, day = 0;
    if (std::sscanf(iso.c_str(), "%d-%d-%d", &year, &month, &day) != 3 || month < 1 || month > 12) return iso;
    return g_pt ? std::to_string(day) + " " + kPt[month - 1] + " " + std::to_string(year) : std::string(kEn[month - 1]) + " " + std::to_string(day) + ", " + std::to_string(year);
}

}

void init(bool notices, bool portuguese, std::function<void()> chime) {
    g_on = notices;
    g_pt = portuguese;
    g_chime = std::move(chime);
}

bool notices() { return g_on; }
void set_notices(bool on) { g_on = on; }

bool tick(bool busy) {
    const Uint32 now = SDL_GetTicks();
    const auto passed = [now](Uint32 at) { return static_cast<Sint32>(now - at) >= 0; };
    if (!g_on) {
        // Off: what is earned meanwhile counts as shown, so that turning them on again does not bring a pile of old ones.
        while (game::next_notice()) {}
        g_notice.reset();
        return std::exchange(g_visible, false);
    }
    if (g_visible) {
        if (busy) {
            g_visible = g_due = false;
            return true;
        }
        if (!passed(g_at)) return false;
        g_notice.reset();
        g_due = game::notice_waits();  // the next of a queue does not wait the whole second again
        g_free = now - kFreeMs;
        g_at = now + kBetweenMs;
        g_visible = false;
        return true;
    }
    if (busy || (!g_notice && !game::notice_waits())) return g_due = false;
    if (!g_due) g_due = true, g_free = now;
    if (!passed(g_free + kFreeMs) || !passed(g_at)) return false;
    if (!g_notice) {
        g_notice = game::next_notice();
        if (!g_notice) return false;
        std::fprintf(stderr, "[achievements] notice: %.*s%s\n", static_cast<int>(g_notice->of.front()->id.size()), g_notice->of.front()->id.data(),
                     g_notice->of.size() > 1 ? (" and " + std::to_string(g_notice->of.size() - 1) + " more").c_str() : "");
        if (g_chime) g_chime();
    }
    g_visible = true;
    g_at = now + kShownMs;
    return true;
}

void show(draw::View &view) {
    if (!g_visible || !g_notice) return;
    const std::vector<const game::Achievement *> &of = g_notice->of;
    const game::Achievement &first = *of.front();
    view.earned.badge = first.id;
    if (g_notice->career && of.size() > 1) {
        view.earned.name = std::to_string(of.size()) + t(" conquistas da sua carreira", " achievements from your career");
        view.earned.detail = count_levels(of);
        return;
    }
    view.earned.name = name(first);
    view.earned.detail = level(first.level);
    if (of.size() > 1) {
        std::vector<std::string> below;
        for (std::size_t i = 1; i < of.size(); ++i) below.push_back(level_inside(of[i]->level));
        view.earned.detail += " · " + (g_pt ? "vale também " + join(below) : join(below) + " too");
    }
    if (g_notice->editor) view.earned.detail += " · Editor";
}

void read_list() { g_list = game::list(); }

int listed() { return static_cast<int>(g_list.size()); }

void show_list(draw::View &view, int chosen) {
    int earned = 0;
    for (const game::Entry &e : g_list) {
        view.badges.push_back({e.achievement->id, e.earned});
        earned += e.earned;
    }
    view.count = std::to_string(earned) + t(" de ", " of ") + std::to_string(g_list.size());
    view.badge = chosen;
    if (chosen < 0 || chosen >= listed()) return;
    const game::Entry &e = g_list[static_cast<std::size_t>(chosen)];
    const game::Achievement &a = *e.achievement;
    view.hint_title = name(a);
    view.hint_level = level(a.level);
    view.hint = std::string(g_pt ? a.pt_how : a.en_how);
    if (e.editor) view.hint += t(" Faça no jogo para tirar a etiqueta.", " Do it in the game to remove the tag.");
    if (e.earned) view.hint_side = t("Ganha em ", "Earned on ") + date(e.date) + (e.editor ? " · Editor" : "");
    else if (a.target > 1) view.hint_side = progress(a, e.progress);
}

}
