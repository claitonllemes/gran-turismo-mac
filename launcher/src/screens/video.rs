//! The Video section of Settings: the window and fullscreen, quality, text font, colour grading (LUT, saturation, contrast),
//! MetalFX and the other image effects, and Advanced (32-bit colour, 480p), each in a panel that folds (`video_folds`).
//! The rows, folds and the sidebar it sits in are in `settings.rs`.

use gpui::{AnyElement, Context, ParentElement, Styled, div, img, prelude::FluentBuilder, px};
use gpui_component::Disableable;
use gpui_component::button::Button;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};

use prep::i18n::t;
use prep::tr;

use crate::app::Launcher;
use crate::art::{Icon, Shade};
use crate::settings::{Quality, Settings, TextFont, TextureFilter};
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, note};

use super::settings::{Fold, badge, change, fold, option_row, toggle};

/// What most players change first, in panels that start folded: how sharp (quality), how big
/// (fullscreen) and what shape (widescreen, and filling a 16:10 screen in races). The image options that
/// stay on their defaults for almost everyone fold under Advanced, with a line saying which
/// are on. Each option says in one line what it does; the (i) beside its name adds what the
/// line leaves out. The game reads the settings when it opens, which only needs saying while
/// it is open.
pub fn render(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let settings = this.backend.settings.clone();
    let mut out = Vec::new();
    if this.backend.busy == Busy::Playing {
        out.push(any(note(
            p,
            Tone::Info,
            t(
                "O jogo está aberto: as mudanças valem na próxima vez que ele abrir.",
                "The game is open: changes apply the next time it opens.",
            ),
        )
        .my(px(0.))));
    }
    out.push(quality(this, p, &settings, cx));
    let mut display = vec![
        toggle(
            p,
            "fullscreen",
            t("Tela cheia", "Fullscreen"),
            t(
                "Abre o jogo em tela cheia.",
                "Opens the game in fullscreen.",
            ),
            t(
                "Durante o jogo, F11 ou o menu (Esc) alternam entre janela e tela cheia.",
                "While playing, F11 or the menu (Esc) switch between window and fullscreen.",
            ),
            settings.fullscreen,
            true,
            |s, on| s.fullscreen = on,
            cx,
        ),
        toggle(
            p,
            "widescreen",
            "Widescreen",
            t("Janela e imagem em 16:9.", "16:9 window and picture."),
            t(
                "O jogo desenha em 16:9 mesmo com o save em 4:3, e o save não muda.",
                "The game draws in 16:9 even with a 4:3 save, and the save does not change.",
            ),
            settings.widescreen,
            true,
            |s, on| s.widescreen = on,
            cx,
        ),
    ];
    // Filling the screen needs the 16:9 picture, so it shows under widescreen only when it is on.
    if settings.widescreen {
        display.push(any(div().pl(px(20.)).child(toggle(
            p,
            "fill-screen",
            t("Preencher a tela nas corridas", "Fill the screen in races"),
            t(
                "Numa tela 16:10, como a do MacBook, a corrida ocupa a tela toda.",
                "On a 16:10 screen, such as a MacBook's, races use the whole screen.",
            ),
            t(
                "O 3D mostra mais em cima e embaixo; o HUD, o texto e o retrovisor ficam como em \
                 16:9. Menus, vídeos e o modo foto continuam com faixas. Uma mudança vale na \
                 corrida seguinte.",
                "The 3D shows more above and below; the HUD, text and mirror stay as in 16:9. \
                 Menus, movies and photo mode keep their bars. A change applies from the next \
                 race.",
            ),
            settings.fill_screen,
            true,
            |s, on| s.fill_screen = on,
            cx,
        ))));
    }
    display.push(option_row(
        p,
        "text-font",
        t("Fonte do texto", "Text font"),
        match settings.text_font {
            TextFont::Original => t(
                "A letra do próprio GT4, nítida.",
                "GT4's own lettering, sharp.",
            ),
            TextFont::Outfit => t(
                "Os menus e o HUD na fonte do launcher.",
                "Menus and HUD in the launcher's font.",
            ),
        },
        t(
            "As duas são desenhadas a partir do seu disco, nos espaços e no espaçamento do GT4. O \
             Outfit não tem itálico: os números do HUD ficam retos. Na primeira vez com o \
             Outfit, o texto é preparado em cerca de meio minuto antes do jogo abrir.",
            "Both are drawn from your disc, in GT4's boxes and spacing. Outfit has no italic: the \
             HUD's numbers stand upright. The first time with Outfit, the text is prepared in \
             about half a minute before the game opens.",
        ),
        text_font_menu(p, &settings, cx),
    ));
    let mut shown = vec![
        if settings.fullscreen {
            t("Tela cheia", "Fullscreen")
        } else {
            t("Janela", "Window")
        },
        if settings.widescreen {
            "Widescreen"
        } else {
            "4:3"
        },
    ];
    if settings.text_font != TextFont::Original {
        shown.push(settings.text_font.label());
    }
    out.push(fold(
        p,
        "video-display",
        Icon::Video,
        t("Tela", "Display"),
        shown.join(" · "),
        &this.video_display,
        video_folds,
        1,
        display,
        cx,
    ));
    out.push(colour(this, p, &settings, cx));
    out.push(effects(this, p, &settings, cx));
    out.push(advanced(this, p, &settings, cx));
    out
}

/// Video's panels, in order: one open folds the others.
fn video_folds(this: &mut Launcher) -> Vec<&mut Fold> {
    vec![
        &mut this.video_quality,
        &mut this.video_display,
        &mut this.video_color,
        &mut this.video_effects,
        &mut this.video_advanced,
    ]
}

/// Colour grading (#246): the LUT the game's picture is shown through, from the player's `.cube`
/// files in `luts/`, its intensity, the saturation (#253, with or without a LUT) and the folder. Off
/// by default; the game's menu (Esc) has the same three rows to compare while driving, without
/// keeping them.
fn colour(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let chosen = settings.lut.as_deref();
    let found = chosen.and_then(|file| this.luts.iter().find(|lut| lut.file == file));
    let hint: String = match (chosen, found) {
        (Some(file), None) => tr!(
            "{} não está na pasta luts: o jogo abre sem LUT.",
            "{} is not in the luts folder: the game opens without a LUT.",
            file
        ),
        (Some(_), Some(lut)) if lut.problem.is_some() => tr!(
            "Este arquivo não serve ({}): o jogo abre sem LUT.",
            "This file does not work ({}): the game opens without a LUT.",
            lut.problem.as_deref().unwrap_or("")
        ),
        (None, _) if this.luts.is_empty() => t(
            "Ponha arquivos .cube na pasta luts para escolher um aqui.",
            "Put .cube files in the luts folder to choose one here.",
        )
        .into(),
        _ => t(
            "Muda as cores da imagem do jogo, como um filtro de cor.",
            "Changes the colours of the game's picture, like a colour filter.",
        )
        .into(),
    };
    let mut rows = vec![option_row(
        p,
        "lut",
        "LUT",
        hint,
        t(
            "Arquivos .cube 3D (17, 33 ou 65 pontos) feitos para imagens Rec.709. LUTs de \
                 conversão de câmera (S-Log, V-Log, LogC para Rec.709) esperam uma imagem log e \
                 deixam o jogo lavado. Vídeos e corridas mudam; o menu do jogo não. No menu do \
                 jogo (Esc), em Tela, dá para trocar a LUT e a intensidade jogando; a escolha \
                 guardada é a daqui.",
            "3D .cube files (17, 33 or 65 points) made for Rec.709 pictures. Camera \
                 conversion LUTs (S-Log, V-Log, LogC to Rec.709) expect a log picture and wash \
                 the game out. Movies and races change; the game's menu does not. The game's \
                 menu (Esc) has the LUT and the intensity under Display, to switch them while \
                 playing; the choice kept is the one here.",
        ),
        lut_menu(p, &this.luts, chosen, cx),
    )];
    // The intensity adjusts the LUT, so it shows under it, set in, only while one is chosen.
    if chosen.is_some() {
        rows.push(any(div().pl(px(20.)).child(option_row(
            p,
            "lut-amount",
            t("Intensidade", "Intensity"),
            t(
                "Quanto da LUT aparece sobre a imagem original.",
                "How much of the LUT shows over the original picture.",
            ),
            t(
                "Em 100% a imagem é a da LUT; abaixo disso, uma mistura com a original.",
                "At 100% the picture is the LUT's; below that, a mix with the original.",
            ),
            amount_menu(p, settings, cx),
        ))));
    }
    rows.extend([
        option_row(
            p,
            "saturation",
            t("Saturação", "Saturation"),
            t(
                "A força das cores, com ou sem LUT.",
                "How strong the colours are, with or without a LUT.",
            ),
            t(
                "100% deixa as cores como estão. Acima disso sobem mais as cores apagadas e menos \
                 as que já são fortes, para não estourar; abaixo, todas perdem cor por igual. \
                 Vem depois da LUT. O menu do jogo (Esc) também tem, em Tela.",
                "100% leaves the colours as they are. Above that the dull colours rise most and \
                 the strong ones least, so they do not clip; below it, all lose colour alike. It \
                 comes after the LUT. The game's menu (Esc) has it too, under Display.",
            ),
            saturation_menu(p, settings, cx),
        ),
        option_row(
            p,
            "contrast",
            t("Contraste", "Contrast"),
            t(
                "Uma curva em S na luminosidade da imagem.",
                "An S-curve on the picture's brightness.",
            ),
            t(
                "100% deixa a imagem como está. Acima disso as sombras ficam mais fundas e as \
                 luzes sobem; abaixo, a imagem fica mais lisa. Mantém o matiz e não estoura as \
                 luzes. Vem depois da saturação. O menu do jogo (Esc) também tem, em Tela.",
                "100% leaves the picture as it is. Above that shadows deepen and highlights \
                 rise; below it the picture flattens. It keeps the hue and does not clip the \
                 highlights. It comes after the saturation. The game's menu (Esc) has it too, \
                 under Display.",
            ),
            contrast_menu(p, settings, cx),
        ),
        option_row(
            p,
            "lut-folder",
            t("Pasta das LUTs", "LUT folder"),
            t(
                "Os arquivos .cube ficam na pasta de dados do jogo.",
                "The .cube files live in the game's data folder.",
            ),
            t(
                "A pasta luts dentro da pasta de dados do GT4. A lista aqui se atualiza quando \
                 o launcher volta para a frente.",
                "The luts folder inside GT4's data folder. The list here updates when the \
                 launcher comes back to the front.",
            ),
            any(
                ui::button("lut-folder-open", t("Abrir pasta", "Open folder")).on_click(
                    cx.listener(|this, _, _, cx| {
                        let result = crate::luts::open_folder(&this.backend.root);
                        this.luts = crate::luts::list(&this.backend.root);
                        this.attempt(result, cx);
                    }),
                ),
            ),
        ),
    ]);
    let mut summary = match chosen {
        Some(file) => format!("{} · {}%", crate::luts::name(file), settings.lut_amount()),
        None => t("Desligada", "Off").to_string(),
    };
    if settings.saturation() != 100 {
        summary += &tr!(
            " · saturação {}%",
            " · saturation {}%",
            settings.saturation()
        );
    }
    if settings.contrast() != 100 {
        summary += &tr!(" · contraste {}%", " · contrast {}%", settings.contrast());
    }
    fold(
        p,
        "video-colour",
        Icon::Sliders,
        t("Cor", "Colour"),
        summary,
        &this.video_color,
        video_folds,
        2,
        rows,
        cx,
    )
}

/// The window pass's effects (#252, #332): sharpen, bloom, vignette, film grain and CRT, each from
/// Off to 100%, in the order the game applies them. Off by default; the game's menu (Esc) has the
/// same rows to compare while driving, without keeping them.
fn effects(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let rows = vec![
        option_row(
            p,
            "sharpen",
            t("Nitidez", "Sharpen"),
            t(
                "Realça os detalhes da imagem.",
                "Brings out the picture's detail.",
            ),
            t(
                "Adaptativa: puxa mais as texturas que as bordas fortes e as áreas lisas, para \
                 não criar halos. O MetalFX (em Avançado) já deixa a imagem mais nítida; com \
                 ele ligado, comece baixo.",
                "Adaptive: it pushes textures more than hard edges and flat areas, so it does \
                 not draw halos. MetalFX (under Advanced) already sharpens; with it on, start \
                 low.",
            ),
            effect_menu(
                p,
                "sharpen-menu",
                t("nitidez", "sharpen"),
                settings.sharpen,
                |s, v| s.sharpen = v,
                cx,
            ),
        ),
        option_row(
            p,
            "bloom",
            t("Brilho (bloom)", "Bloom"),
            t(
                "Um brilho suave ao redor das partes muito claras.",
                "A soft glow around the very bright parts.",
            ),
            t(
                "Faróis, sol e reflexos espalham um brilho; cenas escuras não mudam. O HUD claro \
                 também brilha. Custa cerca de 0,2 ms de GPU por quadro a 1080p.",
                "Headlights, the sun and reflections spill a glow; dark scenes do not change. \
                 The bright HUD glows too. It costs about 0.2 ms of GPU per frame at 1080p.",
            ),
            effect_menu(
                p,
                "bloom-menu",
                t("brilho", "bloom"),
                settings.bloom,
                |s, v| s.bloom = v,
                cx,
            ),
        ),
        option_row(
            p,
            "vignette",
            t("Vinheta", "Vignette"),
            t(
                "Escurece os cantos da imagem.",
                "Darkens the corners of the picture.",
            ),
            t(
                "Redonda na tela, em qualquer proporção. O HUD nos cantos também escurece.",
                "Round on the screen, at any shape. The HUD in the corners darkens too.",
            ),
            effect_menu(
                p,
                "vignette-menu",
                t("vinheta", "vignette"),
                settings.vignette,
                |s, v| s.vignette = v,
                cx,
            ),
        ),
        option_row(
            p,
            "grain",
            t("Granulação", "Film grain"),
            t(
                "Um grão de filme que muda a cada quadro.",
                "Film grain that changes every frame.",
            ),
            t(
                "Ruído de brilho, mais fraco nas partes claras. Cobre a imagem toda, HUD \
                 incluído.",
                "Brightness noise, weaker in the bright parts. It covers the whole picture, \
                 the HUD included.",
            ),
            effect_menu(
                p,
                "grain-menu",
                t("granulação", "film grain"),
                settings.grain,
                |s, v| s.grain = v,
                cx,
            ),
        ),
        option_row(
            p,
            "crt",
            "CRT",
            t(
                "Linhas de varredura e a máscara de uma TV de tubo.",
                "Scanlines and a tube TV's mask.",
            ),
            t(
                "As linhas seguem as linhas do jogo. Com menos de 3 pixels da tela por linha do \
                 jogo, como numa tela de 1080p, elas não ficam regulares e somem; a máscara fica. \
                 Em telas maiores aparecem as duas.",
                "The lines follow the game's lines. With fewer than 3 screen pixels per game \
                 line, as on a 1080p screen, they cannot be even and fade out; the mask stays. \
                 On larger screens both show.",
            ),
            effect_menu(p, "crt-menu", "CRT", settings.crt, |s, v| s.crt = v, cx),
        ),
        // Last, as in the game: the HDR lift follows the other effects in the window pass (#330).
        toggle(
            p,
            "hdr",
            "HDR",
            t(
                "Realces acima do branco do papel em telas com HDR.",
                "Highlights above paper white on displays with HDR.",
            ),
            t(
                "Faróis, sol e reflexos passam do branco do papel, até a margem que a tela \
                 oferece no momento. Em tela sem margem de HDR, não faz nada.",
                "Headlights, sun and reflections go past paper white, up to the headroom the \
                 display offers at the moment. On a display without HDR headroom it does nothing.",
            ),
            settings.hdr,
            true,
            |s, on| s.hdr = on,
            cx,
        ),
    ];
    let mut on: Vec<String> = settings
        .effects()
        .iter()
        .map(|&(name, value)| {
            let label = match name {
                "sharpen" => t("Nitidez", "Sharpen"),
                "bloom" => t("Brilho", "Bloom"),
                "vignette" => t("Vinheta", "Vignette"),
                "grain" => t("Granulação", "Grain"),
                _ => "CRT",
            };
            format!("{label} {value}%")
        })
        .collect();
    if settings.hdr {
        on.push("HDR".into());
    }
    let summary = if on.is_empty() {
        t("Desligados", "Off").to_string()
    } else {
        on.join(" · ")
    };
    fold(
        p,
        "video-effects",
        Icon::Sparkles,
        t("Efeitos", "Effects"),
        summary,
        &this.video_effects,
        video_folds,
        3,
        rows,
        cx,
    )
}

/// An effect's menu: Off, then 10% to 100% in steps of 10.
fn effect_menu(
    p: &Palette,
    id: &'static str,
    name: &'static str,
    current: u32,
    set: fn(&mut Settings, u32),
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let muted = p.muted;
    let current = current.min(100);
    let launcher = cx.entity();
    let label = |value: u32| {
        if value == 0 {
            t("Desligado", "Off").to_string()
        } else {
            format!("{value}%")
        }
    };
    any(menu_button(
        id,
        label(current),
        tr!("Mudar {}: {}", "Change {}: {}", name, label(current)),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.)).max_h(px(360.)).scrollable(true);
        for value in (0..=10).map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(value == current, label(value), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| change(this, cx, |s| set(s, value)));
                }),
            );
        }
        menu
    }))
}

/// A button with the current choice and the launcher's caret, for a dropdown menu.
pub(super) fn menu_button(
    id: &'static str,
    label: String,
    accessibility: String,
    disabled: bool,
) -> Button {
    Button::new(id)
        .accessibility_label(accessibility)
        .disabled(disabled)
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .max_w(px(240.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .min_w_0()
                .child(div().text_size(px(14.)).truncate().child(label))
                .child(
                    img(crate::art::icon(Icon::Open, Shade::Muted))
                        .flex_none()
                        .size(px(15.)),
                ),
        )
}

/// A menu line: the check on the chosen one, the text, and a muted detail on the right.
pub(super) fn menu_line(
    chosen: bool,
    text: String,
    detail: Option<String>,
    muted: gpui::Hsla,
) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .w_full()
        .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
            slot.child(img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)))
        }))
        .child(div().flex_1().child(text))
        .when_some(detail, |line, detail| {
            line.child(div().text_size(px(12.)).text_color(muted).child(detail))
        })
}

/// The LUT's menu: Off, then every `.cube` of the folder; a file whose header the game would not
/// take is listed, greyed, with the reason.
fn lut_menu(
    p: &Palette,
    luts: &[crate::luts::Lut],
    chosen: Option<&str>,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let muted = p.muted;
    let launcher = cx.entity();
    let label = chosen
        .map(|file| crate::luts::name(file).to_string())
        .unwrap_or_else(|| t("Desligada", "Off").to_string());
    let chosen = chosen.map(str::to_string);
    let luts = luts.to_vec();
    any(menu_button(
        "lut-menu",
        label.clone(),
        tr!("Mudar a LUT: {}", "Change LUT: {}", label),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(260.)).max_h(px(360.)).scrollable(true);
        let off = launcher.clone();
        let none = chosen.is_none();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| {
                menu_line(none, t("Desligada", "Off").to_string(), None, muted)
            })
            .on_click(move |_, _, cx| {
                off.update(cx, |this, cx| change(this, cx, |s| s.lut = None));
            }),
        );
        for lut in &luts {
            let launcher = launcher.clone();
            let file = lut.file.clone();
            let name = lut.name().to_string();
            let problem = lut.problem.clone();
            let on = chosen.as_deref() == Some(file.as_str());
            let unusable = problem.is_some();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(on, name.clone(), problem.clone(), muted)
                })
                .disabled(unusable)
                .on_click(move |_, _, cx| {
                    let file = file.clone();
                    launcher.update(cx, |this, cx| change(this, cx, |s| s.lut = Some(file)));
                }),
            );
        }
        menu
    }))
}

/// The intensity's menu, 100% down to 10% in steps of 10.
fn amount_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.lut_amount();
    let launcher = cx.entity();
    any(menu_button(
        "lut-amount-menu",
        format!("{current}%"),
        tr!("Mudar a intensidade: {}%", "Change intensity: {}%", current),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.));
        for amount in (1..=10).rev().map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(amount == current, format!("{amount}%"), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| change(this, cx, |s| s.lut_amount = amount));
                }),
            );
        }
        menu
    }))
}

/// The saturation's menu, 150% down to 50% in steps of 10.
fn saturation_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.saturation();
    let launcher = cx.entity();
    any(menu_button(
        "saturation-menu",
        format!("{current}%"),
        tr!("Mudar a saturação: {}%", "Change saturation: {}%", current),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.)).max_h(px(360.)).scrollable(true);
        for saturation in (5..=15).rev().map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(saturation == current, format!("{saturation}%"), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| {
                        change(this, cx, |s| s.saturation = saturation)
                    });
                }),
            );
        }
        menu
    }))
}

/// The contrast's menu (#333), 150% down to 50% in steps of 10.
fn contrast_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.contrast();
    let launcher = cx.entity();
    any(menu_button(
        "contrast-menu",
        format!("{current}%"),
        tr!("Mudar o contraste: {}%", "Change contrast: {}%", current),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.)).max_h(px(360.)).scrollable(true);
        for contrast in (5..=15).rev().map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(contrast == current, format!("{contrast}%"), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| change(this, cx, |s| s.contrast = contrast));
                }),
            );
        }
        menu
    }))
}

/// The first panel: the quality (#297), with the size the game draws at in its header and one line
/// under the choice on what it costs.
fn quality(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let chosen = settings.quality;
    let summary = format!(
        "{} · {}",
        chosen.label(),
        chosen.internal_size(settings.widescreen)
    );
    let rows = vec![option_row(
        p,
        "quality-row",
        t("Qualidade", "Quality"),
        quality_hint(chosen),
        t(
            "O tamanho em que o jogo é desenhado na GPU. A imagem é sempre levada ao tamanho da \
             tela ou da janela; mais linhas desenhadas deixam nítidos os detalhes de longe.",
            "The size the game is drawn at on the GPU. The picture is always taken to the size of \
             the screen or window; more drawn lines sharpen far details.",
        ),
        quality_menu(p, settings, cx),
    )];
    fold(
        p,
        "video-quality",
        Icon::Scan,
        t("Qualidade", "Quality"),
        summary,
        &this.video_quality,
        video_folds,
        0,
        rows,
        cx,
    )
}

/// The line under the quality, for the chosen one.
fn quality_hint(quality: Quality) -> &'static str {
    match quality {
        Quality::Standard => t(
            "Mais leve para a GPU: menos calor e mais bateria.",
            "Lighter on the GPU: less heat and longer battery.",
        ),
        Quality::High => t(
            "O padrão: placas e detalhes de longe mais nítidos, a 60 fps.",
            "The default: sharper signs and far details, at 60 fps.",
        ),
        Quality::Ultra => t(
            "A mais nítida, para telas 4K: usa bem mais GPU e esquenta mais o Mac.",
            "The sharpest, for 4K screens: much more GPU work and a warmer Mac.",
        ),
    }
}

/// A button with the chosen quality; every quality in its menu, each with the size the game draws
/// at, and a check on the chosen one. gpui-component's own caret and check are icons from an asset
/// source the launcher does not load, so both are the launcher's Lucide icons.
fn quality_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.quality;
    let widescreen = settings.widescreen;
    let launcher = cx.entity();
    any(Button::new("quality")
        .accessibility_label(tr!(
            "Mudar a qualidade: {}",
            "Change Quality: {}",
            current.label()
        ))
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(current.label()))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(230.));
            for quality in Quality::ALL {
                let launcher = launcher.clone();
                let size = quality.internal_size(widescreen);
                let chosen = quality == current;
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .w_full()
                            .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
                                slot.child(
                                    img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)),
                                )
                            }))
                            .child(div().flex_1().child(quality.label()))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(muted)
                                    .child(size.clone()),
                            )
                    })
                    .on_click(move |_, _, cx| {
                        launcher.update(cx, |this, cx| change(this, cx, |s| s.quality = quality));
                    }),
                );
            }
            menu
        }))
}

/// A button with the chosen text font (#262); both in its menu, a check on the chosen one.
fn text_font_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let p = *p;
    let current = settings.text_font;
    let launcher = cx.entity();
    any(Button::new("text-font")
        .accessibility_label(tr!(
            "Mudar a fonte do texto: {}",
            "Change Text font: {}",
            current.label()
        ))
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(current.label()))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(160.));
            for font in TextFont::ALL {
                let launcher = launcher.clone();
                let chosen = font == current;
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .w_full()
                            .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
                                slot.child(
                                    img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)),
                                )
                            }))
                            .child(div().flex_1().child(font.label()))
                            .when(font.beta(), |row| row.child(badge(&p, "BETA")))
                    })
                    .on_click(move |_, _, cx| {
                        launcher.update(cx, |this, cx| change(this, cx, |s| s.text_font = font));
                    }),
                );
            }
            menu
        }))
}

/// A button with the chosen texture filtering (#319); its choices in a menu, a check on the chosen one.
fn texture_filter_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let _ = p;
    let current = settings.texture_filter;
    let launcher = cx.entity();
    any(Button::new("texture-filter")
        .accessibility_label(tr!(
            "Mudar o filtro de texturas: {}",
            "Change Texture filtering: {}",
            current.label()
        ))
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(current.label()))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(160.));
            for filter in TextureFilter::ALL {
                let launcher = launcher.clone();
                let chosen = filter == current;
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .w_full()
                            .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
                                slot.child(
                                    img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)),
                                )
                            }))
                            .child(div().flex_1().child(filter.label()))
                    })
                    .on_click(move |_, _, cx| {
                        launcher.update(cx, |this, cx| {
                            change(this, cx, |s| s.texture_filter = filter)
                        });
                    }),
                );
            }
            menu
        }))
}

/// The image options past the console's picture, folded by default: the header names the ones
/// that are on, so their state shows without unfolding.
fn advanced(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let on: Vec<&str> = [
        (settings.color32, t("Cor de 32 bits", "32-bit colour")),
        (
            settings.texture_filter != TextureFilter::Off,
            t("Filtro de texturas", "Texture filtering"),
        ),
        (settings.progressive, "480p"),
        (settings.upscale(), "MetalFX"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    let summary = if on.is_empty() {
        t("Como no PS2", "As on the PS2").to_string()
    } else {
        on.join(" · ")
    };
    let options = {
        vec![
            toggle(
                p,
                "color32",
                t("Cor de 32 bits", "32-bit colour"),
                t(
                    "Corridas sem faixas nem pontilhado no céu e na pintura.",
                    "Races without banding or dither dots in skies and paint.",
                ),
                t(
                    "As corridas saem com 8 bits por cor, em vez dos 5 bits da tela do PS2. Os \
                     menus não mudam. Desligado, a imagem fica como no console.",
                    "Races show 8 bits per colour instead of the PS2 screen's 5. The menus do \
                     not change. Off, the picture stays as on the console.",
                ),
                settings.color32,
                true,
                |s, on| s.color32 = on,
                cx,
            ),
            option_row(
                p,
                "texture-filter",
                t("Filtro de texturas", "Texture filtering"),
                if settings.texture_filter_costly() {
                    t(
                        "Pesa na GPU no Ultra: pode ficar abaixo de 60 fps. Em Padrão e Alta não.",
                        "Heavy on the GPU at Ultra: it may drop below 60 fps. Not at Standard or \
                         High.",
                    )
                } else {
                    t(
                        "Menos cintilação em pistas, muros e placas distantes.",
                        "Less shimmer on distant roads, walls and signs.",
                    )
                },
                t(
                    "Gera mipmaps das texturas que o jogo desenhava sem eles e filtra em ângulo \
                     rasante com 4 ou 8 amostras. Custa cerca de 2 ms de GPU por quadro em Padrão \
                     e Alta, que o resto do emulador esconde: a taxa de quadros não muda. No Ultra \
                     a GPU é o limite e o custo passa de 4 ms, o bastante para ficar abaixo de 60 \
                     fps (medido em Nova York). Desligado, a imagem fica como no console. Vale na \
                     próxima vez que o jogo abrir.",
                    "Builds mipmaps for the textures the game drew without them and filters at \
                     grazing angles with 4 or 8 taps. It costs about 2 ms of GPU per frame at \
                     Standard and High, which the rest of the emulator hides: the frame rate does \
                     not change. At Ultra the GPU is the limit and the cost passes 4 ms, enough to \
                     fall below 60 fps (measured on New York). Off, the picture stays as on the \
                     console. It applies the next time the game starts.",
                ),
                texture_filter_menu(p, settings, cx),
            ),
            toggle(
                p,
                "progressive",
                t("Progressivo (480p)", "Progressive (480p)"),
                t(
                    "Corridas em quadros inteiros, sem linhas dobradas.",
                    "Races in full frames, without doubled lines.",
                ),
                t(
                    "Usa o modo 480p do próprio jogo. Os menus do jogo seguem em 480i, e o save \
                     não muda.",
                    "Uses the game's own 480p mode. The game's menus stay 480i, and the save \
                     does not change.",
                ),
                settings.progressive,
                true,
                |s, on| s.progressive = on,
                cx,
            ),
            toggle(
                p,
                "metalfx",
                "MetalFX",
                t(
                    "Bordas e texto mais definidos quando a janela é maior que a imagem.",
                    "Crisper edges and text when the window is larger than the picture.",
                ),
                t(
                    "O ampliador da Apple. Não acrescenta detalhe como a qualidade Alta.",
                    "Apple's upscaler. It does not add detail like High quality does.",
                ),
                settings.upscale(),
                true,
                |s, on| s.metalfx = on,
                cx,
            ),
        ]
    };
    fold(
        p,
        "video-advanced",
        Icon::Sliders,
        t("Avançado", "Advanced"),
        summary,
        &this.video_advanced,
        video_folds,
        4,
        options,
        cx,
    )
}
