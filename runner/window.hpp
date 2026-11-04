#pragma once

#include <functional>
#include <string>

// controls: a file from --controls that replaces the default key and controller bindings, or empty
bool open_window(bool fullscreen, const std::string &controls);
int run_window(const std::function<int()> &emulate);
