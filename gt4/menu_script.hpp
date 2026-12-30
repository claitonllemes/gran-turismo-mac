#pragma once

// Instructions of ours in GT Mode's script. Its pages (the map, Home, the garage, the events, the shops) are one script, projects/gtmode/gtmode.adc, a list
// of instructions for a virtual machine, which the game reads one by one: two hooks (menu_script.cpp) add more at its end. They are written here by `Code`.
// No instruction of the game is changed or copied: ours keep some functions of the script under a second name and put in their place a function that calls
// them. The format is in docs/game-notes.md, "The menus' scripts".

#include <bit>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace gt4 {

// Writes instructions in the format of the script's file: a line number, the operation and its operands. A block (the file, or a function) has a numbered
// place for each name it uses. A value nil makes a jump crash, so what is tested is always a number.
class Code {
public:
    using Path = std::initializer_list<std::string_view>;

    explicit Code(std::uint32_t first_place) : used_(first_place), first_(first_place) {}
    // The body of a function: its parameters have the first places, and the one after them is the machine's.
    explicit Code(Path parameters) {
        for (const auto name : parameters) place(name);
        ++used_;
    }

    // Values: a variable or function of the modules (`outer::name` with each part given), a parameter or local variable, a constant.
    Code &global(Path path) { return global_place(path), op(kEval); }
    Code &global(std::string_view name) { return global({name}); }
    Code &local(std::string_view name) { return local_place(name), op(kEval); }
    Code &number(int value) { return op(kInt), u32(static_cast<std::uint32_t>(value)); }
    Code &real(float value) { return op(kFloat), u32(std::bit_cast<std::uint32_t>(value)); }
    Code &text(std::string_view value) { return op(kText), str(value); }
    Code &nil() { return op(kNil); }
    // What is done with the value before.
    Code &attribute(std::string_view name) { return attribute_place(name), op(kEval); }
    Code &at() { return binary("[]"), op(kEval); } // an item of a list, with the list and its place before
    Code &child(std::string_view name) { return text(name).at(); }
    Code &binary(std::string_view operation) { return op(kBinary), str(operation); } // with the two values before: "==", "<", "[]"
    Code &is_nil() { return nil().binary("=="); }
    Code &call(int arguments) { return op(kCall), u32(static_cast<std::uint32_t>(arguments)), op(kEval); }

    // A place, then a value, then assign().
    Code &global_place(Path path) {
        const std::string full = joined(path);
        op(kVariable), u32(static_cast<std::uint32_t>(path.size() + 1));
        for (const auto part : path) str(part);
        return str(full), u32(place(full));
    }
    Code &global_place(std::string_view name) { return global_place({name}); }
    Code &local_place(std::string_view name) { return op(kVariable), u32(1), str(name), u32(place(name)); }
    Code &attribute_place(std::string_view name) { return op(kAttribute), str(name); }
    Code &assign() { return op(kAssign), end(); }
    Code &increment() { return op(kChange), str("@++"), end(); } // of the place before

    Code &end() { return op(kPop); }                      // the end of a statement
    Code &give() { return end(), op(kState), byte(1); }   // a function's return with the value before
    Code &finish() { return op(kState), byte(0); }        // the end of a module, and of the file
    // Jumps to land() when the value before is 0.
    std::size_t skip_if_zero() {
        op(kJumpIfZero), u32(0);
        return bytes_.size() - 4;
    }
    Code &land(std::size_t jump) { return std::memcpy(bytes_.data() + jump, &count_, 4), *this; }

    // A place to jump back to, and the jump.
    std::uint32_t here() const { return count_; }
    Code &jump(std::uint32_t to) { return op(kJump), u32(to); }

    Code &open_module(Path path) {
        op(kModule), u32(static_cast<std::uint32_t>(path.size() + (path.size() > 1)));
        for (const auto part : path) str(part);
        if (path.size() > 1) str(joined(path));
        places_.clear(); // the same name is another variable in another module
        return *this;
    }
    Code &close_module() { return places_.clear(), finish(); }
    Code &variable(std::string_view name) { return op(kStatic), str(name), global_place(name); } // a variable of the module, then its first value
    Code &function(std::string_view name, Path parameters, const Code &body) {
        op(kFunction), str(name), str("gt4"), u32(static_cast<std::uint32_t>(parameters.size()));
        for (const auto parameter : parameters) str(parameter);
        u32(body.places()), u32(kStack), u32(body.count_);
        bytes_.insert(bytes_.end(), body.bytes_.begin(), body.bytes_.end());
        return *this;
    }

    std::uint32_t count() const { return count_; }
    std::uint32_t places() const { return used_ - first_; }
    std::span<const std::uint8_t> instruction(std::uint32_t k) const {
        const std::size_t end = k + 1 < count_ ? starts_[k + 1] : bytes_.size();
        return std::span(bytes_).subspan(starts_[k], end - starts_[k]);
    }

private:
    enum Operation : std::uint8_t {
        kAssign = 1,
        kAttribute = 3,
        kBinary = 5,
        kCall = 6,
        kEval = 8,
        kFloat = 9,
        kFunction = 10,
        kInt = 12,
        kJump = 13,
        kJumpIfZero = 15,
        kModule = 21,
        kNil = 22,
        kPop = 24,
        kState = 27,
        kStatic = 28,
        kText = 29,
        kChange = 33,
        kVariable = 36,
    };
    static constexpr std::uint32_t kStack = 16; // values a function of ours has at once, at most

    static std::string joined(Path path) {
        std::string out;
        for (const auto part : path) out.append(out.empty() ? "" : "::").append(part);
        return out;
    }
    Code &op(Operation operation) {
        starts_.push_back(bytes_.size());
        return ++count_, u32(count_), byte(operation);
    }
    Code &byte(std::uint8_t value) { return bytes_.push_back(value), *this; }
    Code &u32(std::uint32_t value) {
        for (int k = 0; k < 4; ++k) byte(static_cast<std::uint8_t>(value >> 8 * k));
        return *this;
    }
    Code &str(std::string_view value) {
        byte(static_cast<std::uint8_t>(value.size())), byte(static_cast<std::uint8_t>(value.size() >> 8));
        bytes_.insert(bytes_.end(), value.begin(), value.end());
        return *this;
    }
    std::uint32_t place(std::string_view name) {
        for (const auto &[known, at] : places_)
            if (known == name) return at;
        places_.emplace_back(name, used_);
        return used_++;
    }

    std::uint32_t used_ = 0, first_ = 0, count_ = 0;
    std::vector<std::pair<std::string, std::uint32_t>> places_;
    std::vector<std::size_t> starts_;
    std::vector<std::uint8_t> bytes_;
};

// The module all the pages are in, and the parameter their functions have.
inline constexpr std::string_view kProject = "GTmodeProject", kContext = "context";

void add_event_garage(Code &file); // the Garage button on an event's page (event_garage.cpp)
void add_owned_cars(Code &file);   // the mark on the cars already owned, in the shops (owned_cars.cpp)

}
