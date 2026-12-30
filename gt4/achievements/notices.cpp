#include "gt4/achievements/notices.hpp"

#include <algorithm>

namespace gt4::achievements {

namespace {

void highest_first(Notice &n) {
    std::ranges::stable_sort(n.of, [](const Achievement *a, const Achievement *b) { return a->level > b->level; });
}

}

bool Notices::waits(const Achievement &a) const {
    return std::ranges::any_of(waiting_, [&](const Notice &n) { return std::ranges::find(n.of, &a) != n.of.end(); });
}

void Notices::add(const Catalogue &catalogue, const Kept &kept, const std::vector<News> &news, bool played_before) {
    const auto new_now = [&](const Achievement &a) { return std::ranges::any_of(news, [&](const News &n) { return n.id == a.id && !n.cleared; }); };
    if (played_before || first_) {
        Notice summary{.of = {}, .career = true};
        for (const Achievement &a : catalogue.achievements) {
            const Earned *e = kept.find(a.id);
            if (e && !e->shown && !waits(a) && (played_before || !new_now(a))) summary.of.push_back(&a);
        }
        if (!summary.of.empty()) {
            if (waiting_.empty() || !waiting_.back().career) waiting_.push_back(std::move(summary));
            else waiting_.back().of.insert(waiting_.back().of.end(), summary.of.begin(), summary.of.end());
            highest_first(waiting_.back());
            waiting_.back().editor = kept.find(waiting_.back().of.front()->id)->editor;
        }
    }
    first_ = false;
    if (played_before) return;
    Notice medals;
    const Achievement *whole_list = nullptr; // it crowns the others, so its notice is the last
    for (const Achievement &a : catalogue.achievements) {
        if (!new_now(a)) continue;
        if (a.when.kind == Kind::LicenseMedals) medals.of.push_back(&a);
        else if (a.when.kind == Kind::AchievementsEarned) whole_list = &a;
        else waiting_.push_back({.of = {&a}, .editor = kept.find(a.id)->editor});
    }
    if (!medals.of.empty()) {
        highest_first(medals);
        medals.editor = kept.find(medals.of.front()->id)->editor;
        waiting_.push_back(std::move(medals));
    }
    if (whole_list) waiting_.push_back({.of = {whole_list}, .editor = kept.find(whole_list->id)->editor});
}

std::optional<Notice> Notices::next(Kept &kept) {
    if (waiting_.empty()) return std::nullopt;
    Notice n = std::move(waiting_.front());
    waiting_.erase(waiting_.begin());
    for (const Achievement *a : n.of) kept.mark_shown(a->id);
    kept.save();
    return n;
}

}
