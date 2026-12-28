// The controller's Home / Guide button belongs to gt4-run, not to macOS (#120).
//
// macOS binds the Home button to a system gesture: a single press brings Apple's Games app forward (or the Game
// Overlay, for an app that declares itself a game). The game asks for the button with preferredSystemGestureState =
// GCSystemGestureStateDisabled on every controller, whichever SDL driver reads it, including controllers connected later.
//
// macOS 27 honors that request only when the per-app Home button setting in System Settings defers to the app; by
// default it keeps the button and ignores the request. The setting is stored per bundle identifier, which is why
// prep builds gt4-run inside an app bundle that shares the launcher's identifier: a bare executable has no setting at
// all. home_button() reads the setting and open_home_button_settings() opens Settings on it for the player.
//
// The class that does it, GCControllerHomeButtonSettingsManager, is new in macOS 27 and is only ever named in a string:
// the player's Mac links this file with its own SDK, and one older than 27 does not have the symbol, not even as a weak
// one, so @available alone still fails the installation at the link (#399).

#include "home_button.hpp"

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <GameController/GameController.h>

#include <cstdio>

// What is used of GCControllerHomeButtonSettingsManager, with its enums as the NSInteger they are.
@protocol HomeButtonSettings <NSObject>
- (NSInteger)readControllerHomeButtonInAppActionWithError:(NSError **)error;
- (BOOL)openControllerHomeButtonSettingsForActivity:(NSInteger)activity error:(NSError **)error;
@end

namespace runner {

namespace {

constexpr NSInteger kInAppActionDefault = 0;            // GCControllerHomeButtonSettingInAppActionDefault
constexpr NSInteger kInAppActionDefer = 1;              // ...Defer
constexpr NSInteger kInAppActionDisabled = NSIntegerMax;  // ...Disabled
constexpr NSInteger kCustomizeInAppAction = 2;          // GCControllerHomeButtonSettingsCustomizeInAppActionActivity

// nil before macOS 27.
id<HomeButtonSettings> home_button_settings() {
    if (@available(macOS 27.0, *)) return [[NSClassFromString(@"GCControllerHomeButtonSettingsManager") alloc] init];
    return nil;
}

void claim(GCController *controller, const char *when) {
    int bound = 0, disabled = 0;
    for (NSString *name in controller.physicalInputProfile.buttons) {
        GCControllerButtonInput *button = controller.physicalInputProfile.buttons[name];
        if (!button.boundToSystemGesture) continue;
        ++bound;
        button.preferredSystemGestureState = GCSystemGestureStateDisabled;
        if (button.preferredSystemGestureState == GCSystemGestureStateDisabled) ++disabled;
    }
    const char *setting = "";
    switch (home_button()) {
    case HomeButton::game: setting = ", setting lets the game take it"; break;
    case HomeButton::system: setting = ", setting keeps it for macOS (System Settings, Game Controllers)"; break;
    case HomeButton::unknown: setting = ", no per-app setting"; break;
    }
    std::fprintf(stderr, "[home] %s controller \"%s\": %d of %d system-gesture buttons claimed%s\n", when, controller.vendorName.UTF8String ?: "?", disabled, bound, setting);
}

} // namespace

void claim_home_button() {
    static bool claimed = false;
    if (claimed) return;
    claimed = true;
    for (GCController *controller in GCController.controllers) claim(controller, "known");
    [NSNotificationCenter.defaultCenter addObserverForName:GCControllerDidConnectNotification object:nil queue:NSOperationQueue.mainQueue
                                                usingBlock:^(NSNotification *note) { claim(static_cast<GCController *>(note.object), "connected"); }];
}

HomeButton home_button() {
    // Reading is only permitted while a controller is connected, and fails without a bundle identifier.
    if (GCController.controllers.count == 0) return HomeButton::unknown;
    id<HomeButtonSettings> settings = home_button_settings();
    if (!settings) return HomeButton::unknown;
    NSError *error = nil;
    switch ([settings readControllerHomeButtonInAppActionWithError:&error]) {
    case kInAppActionDefer:
    case kInAppActionDisabled: return HomeButton::game;
    case kInAppActionDefault: return HomeButton::system;
    default: return HomeButton::unknown;
    }
}

bool open_home_button_settings() {
    id<HomeButtonSettings> settings = home_button_settings();
    if (!settings) return false;
    NSError *error = nil;
    const BOOL opened = [settings openControllerHomeButtonSettingsForActivity:kCustomizeInAppAction error:&error];
    if (!opened) std::fprintf(stderr, "[home] could not open the Home button settings: %s\n", error ? error.localizedDescription.UTF8String : "?");
    return opened;
}

std::string frontmost_app() {
    NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (!app) return "none";
    NSString *name = app.bundleIdentifier ?: app.localizedName ?: @"?";
    return std::string(name.UTF8String) + " (pid " + std::to_string(app.processIdentifier) + ")";
}

void warm_key_events() {
    @autoreleasepool {
        for (const CGKeyCode code : {CGKeyCode{125}, CGKeyCode{11}})  // the down arrow (a function key: it goes through the menus) and B
            for (const bool down : {true, false}) {
                CGEventRef key = CGEventCreateKeyboardEvent(nullptr, code, down);
                if (!key) return;
                if (NSEvent *event = [NSEvent eventWithCGEvent:key]) [NSApp sendEvent:event];
                CFRelease(key);
            }
    }
}

} // namespace runner
