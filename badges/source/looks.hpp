// How each badge is framed and lit, by the achievement's id in gt4/achievements/catalogue.txt.
#pragma once
#include <map>
#include <string>
#include "bronze.hpp"
#include "gold.hpp"
#include "legendary.hpp"
#include "silver.hpp"
using Scene = Hit (*)(V);
// half: how much of the scene fits (larger is smaller on the badge). thr: how much light counts as lit. cx, cy: what the badge is centred on.
// key: where the light comes from. rim, crease: extra light on an edge, a dark line where the surface turns by more than that (0: none).
struct Look {
    Scene f;
    double half, thr, cx, cy;
    V key;
    double rim, crease, shadow = .65;
};
// clang-format off: one badge a row
const std::map<std::string, Look> LOOKS = {
    // Bronze
    {"strong-coffee", {coffee, 1.68, .37, .0, -.05, {-.62, .60, .62}, 0, .72}},
    {"mud-on-the-tires", {tire, 1.50, .34, .0, -.05, {-.5, .62, .75}, .0, 0}},
    {"bronze-license", {cone, 1.70, .30, -.01, -.21, {-.50, .60, .66}, 0, .72, .35}},
    {"first-mission", {flag, 1.66, .20, .0, -.02, {-.45, .40, .75}, 0, 0, .3}},
    {"first-steps", {pedals, 1.62, .33, -.03, -.12, {-.45, .62, .66}, 0, .72}},
    {"french-style", {arch, 1.76, .36, .0, -.02, {-.40, .55, .74}, 0, 0}},
    {"muscle-car", {muscle, 1.52, .33, .0, -.13, {-.40, .66, .62}, 0, .72, .4}},
    {"museum-piece", {oldcar, 1.62, .34, .02, .0, {-.50, .66, .60}, 0, .72}},
    {"spec-sheet", {sheet, 1.52, .36, .05, -.04, {-.50, .55, .70}, 0, .72}},
    {"300-club", {gauge, 1.62, .33, 0, .023, {-.35, .40, .85}, 0, 0}},
    {"timeline", {glass, 1.90, .34, -.02, -.08, {-.62, .55, .60}, 0, .72}},
    {"raw-power", {turbo, 1.42, .33, .16, -.04, {-.50, .60, .62}, 0, .72, .4}},
    {"first-keys", {key, 1.20, .42, .12, .16, {-.45, .55, .75}, 0, .80}},
    {"collector", {keyring, 1.57, .33, 0.07, 0.19, {-.45, .55, .70}, 0, 0, .2}},
    // Silver
    {"silver-license", {keyseal, 1.46, .30, .08, .17, {-.45, .50, .74}, 0, 0, .3}},
    {"mission-underway", {compass, 1.76, .33, 0, .10, {-.45, .50, .75}, 0, 0, .3}},
    {"world-champion", {worldcup, 1.66, .30, 0, -.02, {-.40, .50, .76}, 0, .72, .5}},
    {"the-long-road", {signpost, 1.40, .33, .02, .10, {-.42, .48, .77}, 0, .72, .3}},
    {"professional", {wheel, 1.55, .33, 0, 0, {-.40, .55, .75}, 0, .72, .3}},
    {"rising-sun", {lucky, 1.48, .28, .08, -.10, {-.45, .50, .74}, 0, 0, .3}},
    {"route-66", {shield, 1.24, .33, .075, -.01, {-.45, .50, .74}, 0, 0, .35}},
    {"old-continent", {colosseum, 1.96, .33, .04, -.21, {-.40, .55, .74}, 0, 0, .3}},
    {"off-the-road", {offroader, 1.62, .28, .12, 0, {.42, .55, .72}, 0, .72, .15}},
    {"tea-time", {teacup, 1.68, .33, .06, -.03, {-.40, .55, .74}, 0, .72, .4}},
    {"autobahn", {pretzel, 1.82, .20, .01, 0, {-.35, .50, .79}, 0, .6, .15}},
    {"factory-fresh", {robot, 1.60, .33, 0, -.10, {-.45, .50, .74}, 0, .72, .4}},
    {"featherweight", {feather, 1.36, .33, 0, 0, {-.45, .50, .74}, 0, 0}},
    {"first-love", {mirror, 1.50, .33, 0, 0, {-.45, .50, .74}, 0, 0, .3}},
    {"used-and-abused", {odometer, 1.92, .28, -.03, -.10, {-.40, .50, .77}, 0, 0, .25}},
    {"sloppy-owner", {oiljug, 1.46, .28, 0, -.10, {.10, .50, .86}, 0, 0, .3}},
    {"400-club", {limit, 1.36, .28, .08, .02, {-.40, .50, .77}, 0, 0, .3}},
    {"bloodline", {dna, 1.40, .33, .02, 0, {-.45, .45, .77}, 0, 0, .3}},
    {"last-to-first", {tortoise, 1.60, .30, .02, -.02, {-.40, .60, .70}, 0, 0, .3}},
    {"blink-of-an-eye", {startlights, 1.76, .30, 0, -.06, {-.42, .52, .74}, 0, 0, .3}},
    {"getting-serious", {glove, 1.46, .30, 0, -.12, {-.45, .50, .74}, 0, 0, .3}},
    {"out-of-space", {parkmeter, 1.50, .33, -0.06, -0.15, {-.45, .50, .74}, 0, 0, .3}},
    // Gold
    {"gold-license", {helmet, 1.38, .15, .02, .0, {-.24, .46, .85}, 0, 0, .3}},
    {"king-of-formula", {crowned, 1.82, .28, 0, .0, {-.34, .50, .80}, 0, .72, .3}},
    {"no-limits", {nitrous, 1.98, .24, .04, .10, {-.45, .50, .74}, 0, .72, .3}},
    {"rally-master", {rallylamps, 1.80, .22, .12, .11, {-.40, .55, .74}, 0, 0, .3}},
    {"made-in-japan", {kabuto, 1.86, .26, 0, .01, {-.28, .50, .82}, 0, 0, .3}},
    {"all-nighter", {alarm, 1.68, .30, 0, .02, {-.45, .50, .74}, 0, 0, .3}},
    {"insomnia", {owl, 1.60, .05, 0, -.04, {-.20, .40, .90}, 0, 0, .15}},
    {"halfway-there", {fuel, 1.66, .30, 0.03, -0.12, {-.45, .55, .70}, 0, 0, .3}},
    {"shadows-of-le-mans", {prototype, 1.70, .33, -0.07, -0.18, {-.42, .62, .66}, 0, .72, .3}},
    // Legendary
    {"legendary", {trophy, 1.76, .18, 0, .0, {-.32, .50, .80}, 0, 0, .3}},
    {"mission-accomplished", {summit, 1.94, .20, 0.08, 0.01, {-.40, .50, .76}, 0, 0, .3}},
    {"around-the-world", {suitcase, 1.56, .15, .04, -.10, {-.20, .60, .78}, 0, .72, .2}},
    {"private-dealership", {collection, 1.84, .24, -0.02, -0.25, {-.40, .62, .66}, 0, .72, .2}},
    {"nothing-left-to-prove", {diamond, 1.44, .20, -0.029, -0.024, {-.40, .55, .74}, 0, 0, .3}},
};
// clang-format on
