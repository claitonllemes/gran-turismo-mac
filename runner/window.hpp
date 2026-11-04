#pragma once

#include <functional>
#include <string>

// controls: a file from --controls that replaces the default key and controller bindings, or empty
// states_dir: where the menu keeps its quick states, or empty for none; stamp_file: the prep.stamp those states belong to
bool open_window(bool fullscreen, const std::string &controls, const std::string &states_dir, const std::string &stamp_file);
int run_window(const std::function<int()> &emulate);
