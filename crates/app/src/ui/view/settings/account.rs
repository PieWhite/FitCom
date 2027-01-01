//! The Account tab: display name, status, identity, startup and tray preferences, version
//! and the update check. Applying an update is the status bar's chip, not this tab's.

use super::controls::{
    code_inline, control_row, help, help_rich, label, select, switch, Body, Piece,
};
use super::{text_field, SettingsPane};
use crate::ui::commands;
use crate::ui::icons::{Icon, Picture};
use crate::ui::state::UpdateState;
use crate::ui::theme::{self, ThemeId};
use crate::ui::view::widgets::{avatar, face, focus_ring, selectable, Btn, BtnKind};
use crate::ui::view::AppSnapshot;
use crate::ui::Ui;
use gpui_kit::{
    div, img, prelude::FluentBuilder, px, relative, ClipboardItem, Context, ElementId,
    InteractiveElement, IntoElement, ObjectFit, ParentElement, StatefulInteractiveElement, Styled,
    StyledImage, TestSupportExt, Window,
};
use std::rc::Rc;
use std::sync::Arc;

const STATUSES: [(&str, &str); 3] = [("online", "Online"), ("away", "Away"), ("busy", "Busy")];

/// What the Account tab says next to "Check for updates". The full error is spelled out
/// rather than summarised: every way this feed can break is a sentence the user needs.
pub(super) fn update_word(update: Option<&UpdateState>) -> String {
    match update {
        Some(UpdateState::Checking) => "Checking\u{2026}".into(),
        Some(UpdateState::UpToDate) => "You are on the newest version.".into(),
        Some(UpdateState::Downloading { version, .. }) => format!("Fetching {version}\u{2026}"),
        Some(UpdateState::Ready { version }) => {
            format!("Version {version} is downloaded and verified.")
        }
        Some(UpdateState::Failed { error }) if !error.is_empty() => error.clone(),
        Some(UpdateState::Failed { .. }) => "The check failed.".into(),
        None => String::new(),
    }
}

impl SettingsPane {
    pub(super) fn account(
        &mut self,
        snap: &AppSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let s = &snap.s;
        self.sync_name(&s.me.name, window, cx);
        let wanted = STATUSES
            .iter()
            .find(|(id, _)| *id == s.me.status)
            .map_or("Online", |(_, label)| label);
        self.status.sync(
            STATUSES.iter().map(|(_, l)| l.to_string()).collect(),
            wanted,
            window,
            cx,
        );

        let checking = matches!(
            s.update,
            Some(UpdateState::Checking | UpdateState::Downloading { .. })
        );
        let ui = snap.ui.clone();
        let id = s.me.id.clone();
        let (ui_share, share) = (snap.ui.clone(), s.share_activity);
        let share_toggle = Rc::new(move |_: &_, _: &mut _, _: &mut _| {
            commands::set_share_activity(&ui_share, !share)
        });

        let (ui_planet, turns) = (snap.ui.clone(), s.planet_turns);
        let planet_toggle = Rc::new(move |_: &_, _: &mut _, _: &mut _| {
            commands::set_planet_turns(&ui_planet, !turns)
        });

        let (ui_start, autostart) = (snap.ui.clone(), s.autostart);
        let start_toggle = Rc::new(move |_: &_, _: &mut _, _: &mut _| {
            commands::set_autostart(&ui_start, !autostart)
        });
        let (ui_tray, minimize_to_tray) = (snap.ui.clone(), s.minimize_to_tray);
        let tray_toggle = Rc::new(move |_: &_, _: &mut _, _: &mut _| {
            commands::set_minimize_to_tray(&ui_tray, !minimize_to_tray)
        });

        Body::new()
            .h2("Account")
            .p(concat!(
                "Your identity is a UUID generated on first start and stored locally. The display ",
                "name is cosmetic and can change at any time; the others see the new name without ",
                "restarting."
            ))
            .field(
                div()
                    .child(label("Display name"))
                    .child(help("How the other two see you."))
                    .child(
                        control_row().child(text_field(&self.name, 240.)).child(
                            Btn::new("save-name", "Save")
                                .kind(BtnKind::Primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let name = this.name.read(cx).value();
                                    commands::set_display_name(&this.ui, &name);
                                })),
                        ),
                    ),
            )
            .field(
                div()
                    .child(label("Profile picture"))
                    .child(help(concat!(
                        "Shown instead of your initial, also while you are offline. Cropped to a ",
                        "square and made small before it goes to the others."
                    )))
                    .child(
                        control_row()
                            .child(avatar(
                                &s.me.name,
                                s.me.avatar,
                                face(&snap.ui, s.me.picture.as_deref()),
                                32.,
                                None,
                                false,
                            ))
                            .child(
                                Btn::new("pick-avatar", "Choose\u{2026}")
                                    .kind(BtnKind::Ghost)
                                    .on_click(cx.listener(|this, _, _, _| {
                                        commands::pick_avatar(&this.ui)
                                    })),
                            )
                            .when(s.me.picture.is_some(), |r| {
                                r.child(
                                    Btn::new("remove-avatar", "Remove")
                                        .kind(BtnKind::Ghost)
                                        .on_click(cx.listener(|this, _, _, _| {
                                            commands::remove_avatar(&this.ui)
                                        })),
                                )
                            }),
                    ),
            )
            .field(
                div()
                    .child(label("Theme"))
                    .child(help("How FitCom looks on this PC. The others keep their own."))
                    .child(
                        control_row().children(
                            ThemeId::ALL.map(|theme| theme_card(&snap.ui, theme, s.theme == theme)),
                        ),
                    ),
            )
            .when(s.theme == ThemeId::Orbit, |tab| {
                tab.field(switch_row(
                    "Turning planet",
                    &[Piece::Text(concat!(
                        "Only while FitCom is the window in front, so it takes nothing from a ",
                        "game. Off, it stands still."
                    ))],
                    "planet-turns",
                    turns,
                    planet_toggle,
                ))
            })
            .field(
                div()
                    .child(label("Status"))
                    .child(help(concat!(
                        "What the others see next to your name. Volatile: after a restart you are ",
                        "plain online again."
                    )))
                    .child(control_row().child(select("set-status", &self.status, 240., false))),
            )
            .field(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .child(label("Show the game I'm playing").mb(px(2.)))
                            .child(help(concat!(
                                "Shows \"Playing <game>\" under your name for the others while a game ",
                                "fills your screen. Only the name goes over the wire, only on a ",
                                "switch; with this off nothing is sent."
                            ))),
                    )
                    .child(switch("share-activity", s.share_activity, Some(share_toggle))),
            )
            .field(
                div()
                    .child(label("Identity"))
                    .child(help(concat!(
                        "Never copy this between machines. Two peers sharing one identity break ",
                        "chat synchronisation."
                    )))
                    .child(
                        control_row().child(code_inline(&id)).child(
                            Btn::new("copy-identity", "Copy")
                                .kind(BtnKind::Ghost)
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                                }),
                        ),
                    ),
            )
            .field(switch_row(
                "Start with Windows",
                &[Piece::Text("Launch automatically when you sign in to Windows.")],
                "set-autostart",
                s.autostart,
                start_toggle,
            ))
            .field(switch_row(
                "Close button hides to tray",
                &[Piece::Text(
                    "Keep the app running in the tray when you close the window.",
                )],
                "set-tray",
                s.minimize_to_tray,
                tray_toggle,
            ))
            .field(
                div()
                    .child(label("Version"))
                    .child(help(concat!(
                        "Updates come from the signed release feed on GitHub, checked every six ",
                        "hours. Only a build signed with the release key is ever accepted."
                    )))
                    .child(
                        control_row()
                            .child(code_inline(&format!("v{}", s.app_version)))
                            .child(
                                Btn::new("btn-check-update", "Check for updates")
                                    .kind(BtnKind::Ghost)
                                    .icon(Icon::Retry)
                                    .disabled(checking)
                                    .on_click(move |_, _, _| commands::check_update(&ui)),
                            )
                            .child(
                                div()
                                    .max_w(super::controls::ch(12., 58.))
                                    .text_size(px(12.))
                                    .line_height(relative(1.5))
                                    .text_color(crate::ui::theme::TEXT_MUTED)
                                    .child(update_word(s.update.as_ref())),
                            ),
                    ),
            )
    }
}

/// A theme to choose: what it looks like and its name.
fn theme_card(ui: &Arc<Ui>, theme: ThemeId, on: bool) -> impl IntoElement {
    let ui = ui.clone();
    let pane = |w: f32| {
        div()
            .w(px(w))
            .h_full()
            .border_r_1()
            .border_color(CLASSIC_LINE)
    };
    let look = div().w(px(148.)).h(px(90.)).overflow_hidden();
    let look = match theme {
        ThemeId::Classic => look
            .flex()
            .rounded(px(10.))
            .bg(gpui_kit::black())
            .border_1()
            .border_color(CLASSIC_LINE)
            .child(pane(12.))
            .child(pane(34.))
            .child(pane(70.)),
        ThemeId::Orbit => look
            .relative()
            .child(
                img(Picture::Small.path())
                    .size_full()
                    .rounded(px(10.))
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                div()
                    .absolute()
                    .top(px(7.))
                    .bottom(px(7.))
                    .left(px(7.))
                    .w(px(42.))
                    .rounded(px(6.))
                    .bg(gpui_kit::black().opacity(0.6)),
            ),
    };
    selectable(
        div()
            .id(ElementId::Name(format!("theme-{}", theme.name()).into()))
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(7.))
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(theme::TEXT_MUTED)
            .hover(|s| s.bg(theme::BG_HOVER)),
        on,
    )
    .child(look)
    .child(div().px(px(3.)).child(theme.label()))
    .on_click(move |_, _, _| commands::set_theme(&ui, theme))
    .test_support()
}

/// Classic's hairline, also while another theme is on.
const CLASSIC_LINE: gpui_kit::Rgba = gpui_kit::Rgba {
    r: 0.16,
    g: 0.18,
    b: 0.19,
    a: 1.,
};

/// A label and its help on the left, a live preference switch on the right.
fn switch_row(
    title: &'static str,
    help_text: &[Piece],
    id: &'static str,
    on: bool,
    on_click: Rc<dyn Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App)>,
) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .child(label(title).mb(px(2.)))
                .child(help_rich(help_text)),
        )
        .child(switch(id, on, Some(on_click)).test_support())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_words_are_the_ones_of_the_old_tab() {
        assert_eq!(update_word(None), "");
        assert_eq!(
            update_word(Some(&UpdateState::Checking)),
            "Checking\u{2026}"
        );
        assert_eq!(
            update_word(Some(&UpdateState::UpToDate)),
            "You are on the newest version."
        );
        let downloading = UpdateState::Downloading {
            version: "1.8.0".into(),
            received: 1,
            total: 2,
        };
        assert_eq!(update_word(Some(&downloading)), "Fetching 1.8.0\u{2026}");
        let ready = UpdateState::Ready {
            version: "1.8.0".into(),
        };
        assert_eq!(
            update_word(Some(&ready)),
            "Version 1.8.0 is downloaded and verified."
        );
        let failed = UpdateState::Failed {
            error: "feed unreachable".into(),
        };
        assert_eq!(update_word(Some(&failed)), "feed unreachable");
        let silent = UpdateState::Failed {
            error: String::new(),
        };
        assert_eq!(update_word(Some(&silent)), "The check failed.");
    }
}
