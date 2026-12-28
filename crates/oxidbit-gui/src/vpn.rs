//! VPN Gate view: live gate state, verification steps, connection mode and built-in WireGuard.

use crate::app::{banner, page_header};
use crate::theme::*;
use crate::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Layout, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

pub(crate) fn vpn_view(ui: &mut Ui, model: &UiModel, actions: &mut Vec<UiAction>) {
    ScrollArea::vertical()
        .id_salt("ox_vpn_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            let vpn = &model.vpn;

            // Header
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    page_header(
                        ui,
                        "VPN Gate",
                        if vpn.mode == VpnModeUi::Direct {
                            "VPN is optional. Choose a direct connection or a VPN path."
                        } else {
                            "Torrents start only after the VPN is verified end-to-end."
                        },
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        if vpn.checking {
                            "Checking…"
                        } else {
                            "Refresh VPN"
                        },
                        Some(Icon::Refresh),
                        ButtonKind::Secondary,
                        !vpn.checking,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshVpn);
                    }
                    if button(
                        ui,
                        "Open NordVPN",
                        Some(Icon::External),
                        ButtonKind::Secondary,
                        vpn.nord_app_installed,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::OpenNordVpnApp);
                    }
                    if vpn.checking {
                        spinner(ui, 16.0, YELLOW);
                    }
                });
            });
            ui.add_space(10.0);

            let gap = 12.0;
            let left_w = ((full_w - gap) * 0.555).clamp(460.0, 900.0);
            let right_w = (full_w - gap - left_w).max(340.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        vpn_left(ui, model, actions);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(right_w);
                        vpn_right(ui, model, actions);
                    },
                );
            });
            ui.add_space(8.0);
        });
}

fn gate_visual(vpn: &VpnUi) -> (&'static str, &'static str, Color32, Color32, Color32, Icon) {
    if vpn.mode == VpnModeUi::Direct {
        if vpn.gate_open {
            (
                "Direct connection (no VPN)",
                "Torrents use your normal internet connection. No VPN is required.",
                YELLOW,
                YELLOW_SOFT,
                YELLOW_BORDER,
                Icon::Globe,
            )
        } else {
            (
                "Starting direct mode…",
                "Preparing the torrent engine for your normal internet connection.",
                YELLOW,
                YELLOW_SOFT,
                YELLOW_BORDER,
                Icon::Globe,
            )
        }
    } else if vpn.checking && !vpn.gate_open {
        (
            "Checking VPN gate…",
            "Verifying the VPN adapter, default route and public exit IP.",
            YELLOW,
            YELLOW_SOFT,
            YELLOW_BORDER,
            Icon::Shield,
        )
    } else if vpn.gate_open {
        (
            "VPN gate is OPEN",
            "All torrent traffic stays on the verified VPN path.",
            GREEN,
            GREEN_SOFT,
            GREEN_BORDER,
            Icon::ShieldCheck,
        )
    } else {
        (
            "VPN gate is CLOSED",
            "Torrents are held until a NordVPN exit is verified end-to-end.",
            RED,
            RED_SOFT,
            RED_BORDER,
            Icon::ShieldAlert,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VpnTabPhase {
    Direct,
    Checking,
    Steps,
    NotConnected,
}

fn vpn_tab_phase(vpn: &VpnUi) -> VpnTabPhase {
    if vpn.mode == VpnModeUi::Direct {
        return VpnTabPhase::Direct;
    }
    if vpn.gate_open || vpn.adapter_name.is_some() || vpn.wireguard_connected {
        return VpnTabPhase::Steps;
    }
    if vpn.checking || vpn.wireguard_busy {
        return VpnTabPhase::Checking;
    }
    VpnTabPhase::NotConnected
}

fn vpn_left(ui: &mut Ui, model: &UiModel, actions: &mut Vec<UiAction>) {
    let vpn = &model.vpn;
    let phase = vpn_tab_phase(vpn);
    let (title, subtitle, fg, bg, border, icon) = gate_visual(vpn);

    // ---- Hero card ----
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(18, 18, 16, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Status ring
                let (ring, _) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::hover());
                let p = ui.painter();
                let c = ring.center();
                p.circle_filled(c, 34.0, bg);
                p.circle_stroke(c, 34.0, Stroke::new(1.6, fade(fg, 140)));
                if vpn.checking && !vpn.gate_open {
                    let t = ui.input(|i| i.time) as f32;
                    let start = t * 2.2;
                    let mut prev: Option<Pos2> = None;
                    for i in 0..=28 {
                        let a = start + (i as f32 / 28.0) * 4.9;
                        let pt = Pos2::new(c.x + a.cos() * 34.0, c.y + a.sin() * 34.0);
                        if let Some(q) = prev {
                            p.line_segment([q, pt], Stroke::new(2.2, YELLOW));
                        }
                        prev = Some(pt);
                    }
                }
                paint_icon(p, Rect::from_center_size(c, Vec2::splat(32.0)), icon, fg);

                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.add_space(5.0);
                    ui.label(RichText::new(title).font(f_bold(22.0)).color(fg));
                    ui.add_space(1.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(subtitle).font(f_reg(12.5)).color(TEXT_SOFT),
                        )
                        .wrap(),
                    );
                    ui.add_space(5.0);
                    if vpn.mode == VpnModeUi::Direct {
                        ui.label(
                            RichText::new("VPN checks are off in direct mode.")
                                .font(f_reg(11.0))
                                .color(FAINT),
                        );
                    } else {
                        let last = format_ago(vpn.last_checked_unix);
                        ui.label(
                            RichText::new(format!("Last full check: {last}"))
                                .font(f_reg(11.0))
                                .color(FAINT),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    let label = if vpn.mode == VpnModeUi::Direct {
                        if vpn.gate_open { "DIRECT" } else { "STARTING" }
                    } else if vpn.checking && !vpn.gate_open {
                        "CHECKING"
                    } else if vpn.gate_open {
                        "OPEN"
                    } else {
                        "CLOSED"
                    };
                    dot_pill(ui, label, fg, bg, Some(border), fg);
                });
            });
        });

    ui.add_space(10.0);

    // ---- Blockers / all-clear ----
    if !vpn.gate_open && !vpn.checking && vpn.mode != VpnModeUi::Direct {
        if vpn.blockers.is_empty() {
            banner(
                ui,
                Icon::Clock,
                YELLOW,
                YELLOW_SOFT,
                YELLOW_BORDER,
                "No verification result yet.",
                if vpn.mode == VpnModeUi::BuiltIn {
                        "Connect the built-in WireGuard tunnel, then click Refresh VPN. The torrent engine stays stopped until the gate opens."
                    } else {
                        "Connect to NordVPN, then click Refresh VPN. The torrent engine stays stopped until the gate opens."
                    },
            );
        } else {
            Frame::NONE
                .fill(RED_SOFT)
                .stroke(Stroke::new(1.0, RED_BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(margin(14, 14, 11, 11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_icon(ui.painter(), ir, Icon::Alert, RED);
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("Why the gate is closed")
                                .font(f_semi(12.5))
                                .color(RED),
                        );
                    });
                    ui.add_space(5.0);
                    for b in vpn.blockers.iter().take(5) {
                        ui.horizontal(|ui| {
                            let (dr, _) =
                                ui.allocate_exact_size(Vec2::new(12.0, 16.0), Sense::hover());
                            paint_dot(
                                ui.painter(),
                                Pos2::new(dr.left() + 4.0, dr.center().y),
                                2.4,
                                RED,
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(b).font(f_reg(11.5)).color(TEXT_SOFT),
                                )
                                .wrap(),
                            );
                        });
                    }
                    if vpn.blockers.len() > 5 {
                        ui.label(
                            RichText::new(format!("+ {} more", vpn.blockers.len() - 5))
                                .font(f_reg(11.0))
                                .color(FAINT),
                        );
                    }
                });
        }
        ui.add_space(10.0);
    }

    // ---- Key facts ----
    let direct = phase == VpnTabPhase::Direct;
    let adapter_val = if direct {
        "none"
    } else {
        vpn.adapter_name.as_deref().unwrap_or("—")
    };
    let adapter_sub = if direct {
        "no VPN adapter in use"
    } else {
        vpn.adapter_ip.as_deref().unwrap_or("not detected")
    };
    let (route_val, route_sub, route_color) = if direct {
        ("direct", "normal internet route", YELLOW)
    } else if vpn.default_route_via_vpn {
        ("via VPN", "traffic leaves through the tunnel", GREEN)
    } else if vpn.adapter_name.is_some() {
        ("not via VPN", "traffic uses another adapter", RED)
    } else {
        ("unknown", "no VPN adapter detected", FAINT)
    };
    let direct_ip = match (&vpn.external_ip, vpn.external_ip_source) {
        (Some(ip), ExternalIpSourceUi::Direct) => Some(ip.as_str()),
        _ => None,
    };
    let exit_label = if direct { "PUBLIC IP" } else { "EXIT IP" };
    let exit_val = if direct {
        direct_ip.unwrap_or("—")
    } else {
        vpn.exit_ip.as_deref().unwrap_or("—")
    };
    let exit_sub = if direct {
        if direct_ip.is_some() {
            "your IP in direct mode"
        } else {
            "looking up your public IP…"
        }
    } else {
        vpn.exit_country.as_deref().unwrap_or("public exit IP")
    };
    let exit_color = if direct {
        if direct_ip.is_some() { YELLOW } else { FAINT }
    } else if vpn.exit_ip.is_some() {
        TEXT
    } else {
        FAINT
    };
    let net_val = if direct {
        "—"
    } else {
        vpn.exit_org.as_deref().unwrap_or("—")
    };
    let net_sub = if direct {
        "no VPN network"
    } else {
        vpn.exit_asn.as_deref().unwrap_or("ASN unknown")
    };
    let facts: [(&str, &str, &str, Color32); 4] = [
        (
            "ADAPTER",
            adapter_val,
            adapter_sub,
            if direct {
                YELLOW
            } else if vpn.adapter_name.is_some() {
                TEXT
            } else {
                FAINT
            },
        ),
        ("DEFAULT ROUTE", route_val, route_sub, route_color),
        (exit_label, exit_val, exit_sub, exit_color),
        (
            "NETWORK",
            net_val,
            net_sub,
            if !direct && vpn.exit_org.is_some() {
                TEXT
            } else {
                FAINT
            },
        ),
    ];
    ui.columns(4, |cols| {
        for (i, (label, value, sub, color)) in facts.iter().enumerate() {
            let ui = &mut cols[i];
            Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(margin(11, 11, 9, 9))
                .show(ui, |ui| {
                    let w = ui.available_width().max(40.0);
                    ui.set_width(w);
                    ui.label(RichText::new(*label).font(f_semi(9.0)).color(FAINT));
                    ui.add_space(1.0);
                    let fitted_val = fit_text(ui.painter(), value, &f_semi(12.5), w);
                    ui.label(RichText::new(fitted_val).font(f_semi(12.5)).color(*color))
                        .on_hover_text(*value);
                    let fitted_sub = fit_text(ui.painter(), sub, &f_reg(10.5), w);
                    ui.label(RichText::new(fitted_sub).font(f_reg(10.5)).color(MUTED));
                });
        }
    });

    ui.add_space(10.0);

    // ---- Checks / direct public IP ----
    // Skip the VPN verification steps while no VPN is connected (direct mode,
    // or a VPN mode with no usable VPN adapter). Show the user's public IP in
    // its place.
    let show_no_vpn_card = matches!(phase, VpnTabPhase::Direct | VpnTabPhase::NotConnected);
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 13, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if show_no_vpn_card {
                ui.label(
                    RichText::new(if direct {
                        "DIRECT CONNECTION"
                    } else {
                        "VPN NOT CONNECTED"
                    })
                    .font(f_semi(10.0))
                    .color(FAINT),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("YOUR PUBLIC IP").font(f_semi(9.0)).color(FAINT));
                ui.add_space(2.0);
                let ip_text = if direct && !vpn.gate_open {
                    "—"
                } else {
                    direct_ip.unwrap_or("—")
                };
                let fitted_ip = fit_text(ui.painter(), ip_text, &f_mono(17.0), ui.available_width());
                ui.label(
                    RichText::new(fitted_ip)
                        .font(f_mono(17.0))
                        .color(if direct_ip.is_some() && !(direct && !vpn.gate_open) {
                            if direct { YELLOW } else { TEXT }
                        } else {
                            FAINT
                        }),
                )
                .on_hover_text(ip_text);
                ui.add_space(2.0);
                let ip_note = if direct && !vpn.gate_open {
                    "Starting direct mode…"
                } else if direct_ip.is_some() {
                    if direct {
                        "This is the IP peers see while you use a direct connection."
                    } else {
                        "This is your normal connection's public IP. The VPN is not connected."
                    }
                } else if direct {
                    "Looking up your public IP…"
                } else {
                    "Your direct IP is not known yet. The VPN is not connected."
                };
                ui.add(
                    egui::Label::new(RichText::new(ip_note).font(f_reg(11.0)).color(MUTED)).wrap(),
                );
                ui.add_space(8.0);
                let detail = if direct {
                    "VPN verification steps are skipped in direct mode. Torrents use your normal internet connection."
                } else {
                    "VPN adapter, route, DNS and exit-IP steps are skipped until a VPN is connected. Torrents stay held."
                };
                ui.add(
                    egui::Label::new(RichText::new(detail).font(f_reg(11.5)).color(TEXT_SOFT)).wrap(),
                );
                ui.add_space(8.0);
                let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment(
                    [line.left_center(), line.right_center()],
                    Stroke::new(1.0, BORDER_SOFT),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    paint_icon(ui.painter(), Rect::from_center_size(ui.cursor().left_center() + Vec2::new(8.0, 0.0), Vec2::splat(14.0)), Icon::Lock, FAINT);
                    ui.add_space(20.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(if direct {
                                "Direct mode has no VPN checks. Peer traffic is not protected."
                            } else if vpn.mode == VpnModeUi::BuiltIn {
                                "Connect the built-in WireGuard tunnel, then click Refresh VPN to run the full gate check."
                            } else {
                                "Connect to NordVPN, then click Refresh VPN to run the full gate check."
                            })
                            .font(f_reg(11.0))
                            .color(FAINT),
                        )
                        .wrap(),
                    );
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("VERIFICATION STEPS")
                            .font(f_semi(10.0))
                            .color(FAINT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let passed = vpn.checks.iter().filter(|c| c.ok == Some(true)).count();
                        let failed = vpn.checks.iter().filter(|c| c.ok == Some(false)).count();
                        if !vpn.checks.is_empty() {
                            ui.label(
                                RichText::new(format!("{passed} passed · {failed} failed"))
                                    .font(f_reg(10.5))
                                    .color(FAINT),
                            );
                        }
                    });
                });
                ui.add_space(6.0);
                if vpn.checks.is_empty() {
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No verification steps have run yet.")
                                .font(f_reg(12.0))
                                .color(MUTED),
                        );
                        ui.label(
                            RichText::new("Click Refresh VPN to run the full gate check.")
                                .font(f_reg(11.0))
                                .color(FAINT),
                        );
                    });
                    ui.add_space(10.0);
                } else {
                    let n = vpn.checks.len();
                    for (i, check) in vpn.checks.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
                            paint_check_circle(ui.painter(), ir.center(), check.ok, 18.0);
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                ui.add_space(1.0);
                                ui.label(RichText::new(&check.label).font(f_semi(12.0)).color(TEXT));
                                if !check.detail.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&check.detail).font(f_reg(11.0)).color(MUTED),
                                        )
                                        .wrap(),
                                    );
                                }
                                ui.add_space(2.0);
                            });
                        });
                        if i + 1 < n {
                            ui.add_space(3.0);
                            let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                            ui.painter().line_segment(
                                [line.left_center(), line.right_center()],
                                Stroke::new(1.0, BORDER_SOFT),
                            );
                            ui.add_space(3.0);
                        }
                    }
                }
                ui.add_space(6.0);
                let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment([line.left_center(), line.right_center()], Stroke::new(1.0, BORDER_SOFT));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    paint_icon(ui.painter(), Rect::from_center_size(ui.cursor().left_center() + Vec2::new(8.0, 0.0), Vec2::splat(14.0)), Icon::Lock, FAINT);
                    ui.add_space(20.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Local route checks run every 250 ms. A failed check stops the torrent engine in under a second.")
                            .font(f_reg(11.0))
                            .color(FAINT),
                        )
                        .wrap(),
                    );
                });
            }
        });

    let _ = actions;
}

fn vpn_right(ui: &mut Ui, model: &UiModel, actions: &mut Vec<UiAction>) {
    let vpn = &model.vpn;

    // ---- Connection mode ----
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 13, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("CONNECTION MODE").font(f_semi(10.0)).color(FAINT));
            ui.add_space(7.0);
            let w = ui.available_width();
            if mode_option(
                ui,
                w,
                vpn.mode == VpnModeUi::Direct,
                "Direct connection",
                "No VPN. Use your normal internet connection. Peer traffic is not protected.",
                "No VPN",
                if vpn.mode == VpnModeUi::Direct && vpn.gate_open {
                    Some("Active")
                } else {
                    None
                },
            )
            .clicked()
                && vpn.mode != VpnModeUi::Direct
            {
                actions.push(UiAction::SetVpnMode(VpnModeUi::Direct));
            }
            ui.add_space(7.0);
            if mode_option(
                ui,
                w,
                vpn.mode == VpnModeUi::NordApp,
                "NordVPN app",
                "Use the NordVPN app with NordLynx, OpenVPN DCO, or TAP. Recommended for most people.",
                "Default",
                if vpn.mode == VpnModeUi::NordApp && vpn.gate_open { Some("Active") } else { None },
            )
            .clicked()
                && vpn.mode != VpnModeUi::NordApp
            {
                actions.push(UiAction::SetVpnMode(VpnModeUi::NordApp));
            }
            ui.add_space(7.0);
            if mode_option(
                ui,
                w,
                vpn.mode == VpnModeUi::BuiltIn,
                "Built-in WireGuard",
                "Start a native Rust WireGuard tunnel from an official NordVPN .conf file.",
                "Requires admin",
                if vpn.wireguard_connected { Some("Connected") } else { None },
            )
            .clicked()
                && vpn.mode != VpnModeUi::BuiltIn
            {
                actions.push(UiAction::SetVpnMode(VpnModeUi::BuiltIn));
            }
        });

    ui.add_space(10.0);

    // ---- Built-in WireGuard ----
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 13, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                paint_icon(ui.painter(), Rect::from_center_size(ui.cursor().left_center() + Vec2::new(8.0, 0.0), Vec2::splat(15.0)), Icon::Globe, TEAL);
                ui.add_space(18.0);
                ui.label(RichText::new("Built-in WireGuard").font(f_semi(13.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if vpn.wireguard_connected {
                        let (fg, bg, bd) = (GREEN, GREEN_SOFT, GREEN_BORDER);
                        dot_pill(ui, "Tunnel connected", fg, bg, Some(bd), GREEN);
                    }
                });
            });
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Torrent traffic enjoys WireGuard speed without the NordVPN app. Uses an official NordVPN WireGuard config file.",
                    )
                    .font(f_reg(11.5))
                    .color(MUTED),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            for (num, text) in [
                ("1", "Open Nord Account → Advanced settings → Set up NordVPN manually."),
                ("2", "Pick a server, select WireGuard under Available protocols, and download the .conf file."),
                ("3", "Disconnect the NordVPN app, choose the file here, then connect."),
            ] {
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(ir.center(), 8.5, PANEL2);
                    ui.painter().text(ir.center(), Align2::CENTER_CENTER, num, f_semi(9.5), MUTED);
                    ui.add_space(1.0);
                    ui.add(
                        egui::Label::new(RichText::new(text).font(f_reg(11.0)).color(TEXT_SOFT)).wrap(),
                    );
                });
                ui.add_space(2.0);
            }
            ui.add_space(8.0);

            // Config file box
            let box_frame = Frame::NONE
                .fill(INPUT)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(margin(11, 11, 8, 8));
            box_frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CONFIG FILE").font(f_semi(9.0)).color(FAINT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(path) = &vpn.wireguard_config_path {
                            let name = std::path::Path::new(path)
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.clone());
                            let _ = name;
                            pill(ui, "Saved", TEAL, TEAL_SOFT, Some(TEAL_DIM));
                        } else {
                            pill(ui, "Missing", FAINT, PANEL2, Some(BORDER));
                        }
                    });
                });
                ui.add_space(3.0);
                match &vpn.wireguard_config_path {
                    Some(path) => {
                        let shown = fit_text(ui.painter(), path, &f_mono(11.0), ui.available_width());
                        ui.label(RichText::new(shown).font(f_mono(11.0)).color(TEXT_SOFT));
                    }
                    None => {
                        ui.label(
                            RichText::new("No config selected yet")
                                .font(f_reg(11.5))
                                .color(FAINT),
                        );
                    }
                }
            });

            if let Some(summary) = &vpn.wireguard_summary {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    paint_dot(ui.painter(), ui.cursor().left_center() + Vec2::new(5.0, 0.0), 2.6, if vpn.wireguard_connected { GREEN } else { MUTED });
                    ui.add_space(14.0);
                    let shown = fit_text(ui.painter(), summary, &f_reg(11.0), ui.available_width() - 4.0);
                    ui.label(RichText::new(shown).font(f_reg(11.0)).color(MUTED));
                });
            }

            if !vpn.is_admin {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    paint_icon(ui.painter(), ir, Icon::Alert, YELLOW);
                    ui.add_space(1.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Built-in WireGuard needs Administrator rights.")
                                .font(f_reg(11.0))
                                .color(YELLOW),
                        )
                        .wrap(),
                    );
                });
            }

            ui.add_space(10.0);
            let can_connect = vpn.mode == VpnModeUi::BuiltIn
                && vpn.wireguard_config_path.is_some()
                && !vpn.wireguard_busy
                && vpn.is_admin;
            let w = ui.available_width();
            ui.horizontal(|ui| {
                let half = ((w - 8.0) * 0.5).max(120.0);
                if button_sized(
                    ui,
                    "Choose .conf",
                    Some(Icon::Folder),
                    ButtonKind::Secondary,
                    !vpn.wireguard_busy,
                    32.0,
                    12.0,
                    half,
                )
                .clicked()
                {
                    actions.push(UiAction::PickWireGuardConfig);
                }
                if vpn.wireguard_connected {
                    if button_sized(
                        ui,
                        "Disconnect",
                        Some(Icon::Close),
                        ButtonKind::Secondary,
                        !vpn.wireguard_busy,
                        32.0,
                        12.0,
                        half,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::DisconnectBuiltIn);
                    }
                } else if vpn.wireguard_busy {
                    button_sized(ui, "Connecting…", None, ButtonKind::Primary, false, 32.0, 12.0, half);
                    spinner(ui, 16.0, ACCENT);
                } else if button_sized(
                    ui,
                    "Connect",
                    Some(Icon::Shield),
                    ButtonKind::Primary,
                    can_connect,
                    32.0,
                    12.0,
                    half,
                )
                .clicked()
                {
                    actions.push(UiAction::ConnectBuiltIn);
                }
            });
            if vpn.mode != VpnModeUi::BuiltIn && !vpn.wireguard_connected {
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Select “Built-in WireGuard” above to enable Connect.")
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            } else if vpn.wireguard_config_path.is_some() && vpn.mode == VpnModeUi::BuiltIn && !vpn.is_admin {
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Restart OxidBit as Administrator to start the tunnel.")
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            }
            if vpn.wireguard_connected {
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Disconnect the NordVPN app before using the built-in tunnel to avoid route conflicts.")
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            }
        });

    ui.add_space(10.0);

    // ---- Leak guard ----
    let direct = vpn.mode == VpnModeUi::Direct;
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 13, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                let (icon_color, icon_bg) = if direct {
                    (FAINT, PANEL2)
                } else {
                    (GREEN, GREEN_SOFT)
                };
                ui.painter().circle_filled(ir.center(), 13.0, icon_bg);
                paint_icon(ui.painter(), ir.shrink(6.0), Icon::ShieldCheck, icon_color);
                ui.add_space(4.0);
                ui.label(RichText::new("Leak guard").font(f_semi(13.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if direct {
                        if vpn.gate_open {
                            dot_pill(ui, "Off", FAINT, PANEL2, Some(BORDER), FAINT);
                        } else {
                            dot_pill(ui, "Starting", YELLOW, YELLOW_SOFT, Some(YELLOW_BORDER), YELLOW);
                        }
                    } else if vpn.gate_open {
                        dot_pill(ui, "Armed", GREEN, GREEN_SOFT, Some(GREEN_BORDER), GREEN);
                    } else if vpn.leak_guard_armed {
                        dot_pill(ui, "Holding engine", YELLOW, YELLOW_SOFT, Some(YELLOW_BORDER), YELLOW);
                    } else {
                        dot_pill(ui, "Idle", FAINT, PANEL2, Some(BORDER), FAINT);
                    }
                });
            });
            ui.add_space(5.0);
            let body = if direct {
                "VPN gate is off in direct mode. Torrent traffic is not checked for VPN leaks. Switch to the NordVPN app or Built-in WireGuard to use the leak guard."
            } else if vpn.gate_open {
                "The engine is running on the verified VPN path. If the adapter, default route, or exit IP stops checking out, OxidBit stops all torrent traffic in under a second."
            } else if vpn.leak_guard_armed {
                "The gate is closed, so the torrent engine is held stopped. No torrent sockets are open and nothing can leak while you fix the VPN."
            } else {
                "While the gate is closed, the torrent engine is stopped. Once the VPN verifies, the leak guard stays armed."
            };
            ui.add(egui::Label::new(RichText::new(body).font(f_reg(11.5)).color(TEXT_SOFT)).wrap());
            ui.add_space(4.0);
            ui.label(
                RichText::new(if direct {
                    "No VPN tunnel is used. Peer and tracker traffic uses your normal internet connection."
                } else {
                    "Torrent sockets are opened only after adapter, route, DNS and exit-IP checks pass."
                })
                .font(f_reg(10.5))
                .color(FAINT),
            );
        });

    ui.add_space(10.0);

    // ---- Why this stays safe ----
    Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 13, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(if direct {
                    "WHEN YOU USE A VPN MODE"
                } else {
                    "WHY THIS STAYS SAFE"
                })
                .font(f_semi(10.0))
                .color(FAINT),
            );
            ui.add_space(6.0);
            let rows: Vec<(&str, &str)> = if direct {
                vec![
                    ("Direct mode has no VPN protection", "Peer and tracker traffic uses your normal connection. Use NordVPN or Built-in WireGuard if you want the leak guard."),
                    ("Route, not just an adapter name", "An adapter can be “Up” while traffic still leaves through Ethernet. The gate picks the winning default route and requires it to use the VPN."),
                    ("Real exit verification", "Several independent IP services must agree. The exit network must belong to NordVPN, not your ISP."),
                    ("Engine held stopped", "Torrents are only added after the gate opens. If the gate closes, the engine stops instead of falling back to your normal connection."),
                ]
            } else {
                vec![
                    ("Route, not just an adapter name", "An adapter can be “Up” while traffic still leaves through Ethernet. The gate picks the winning default route and requires it to use the VPN."),
                    ("Real exit verification", "Several independent IP services must agree. The exit network must belong to NordVPN, not your ISP."),
                    ("Engine held stopped", "Torrents are only added after the gate opens. If the gate closes, the engine stops instead of falling back to your normal connection."),
                ]
            };
            for (title, text) in rows {
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::new(16.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(Pos2::new(ir.center().x, ir.top() + 8.0), 3.0, TEAL);
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(title).font(f_semi(11.5)).color(TEXT_SOFT));
                        ui.add(egui::Label::new(RichText::new(text).font(f_reg(11.0)).color(MUTED)).wrap());
                    });
                });
                ui.add_space(5.0);
            }
        });
}

fn mode_option(
    ui: &mut Ui,
    width: f32,
    selected: bool,
    title: &str,
    description: &str,
    tag: &str,
    status: Option<&str>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 70.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter().clone();
    let (bg, border) = if selected {
        (ACCENT_SOFT, ACCENT_BORDER)
    } else if hovered {
        (HOVER, BORDER_STRONG)
    } else {
        (PANEL3, BORDER)
    };
    p.rect_filled(rect, CornerRadius::same(8), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    // Radio
    let rc = Pos2::new(rect.left() + 20.0, rect.top() + 22.0);
    p.circle_stroke(
        rc,
        7.5,
        Stroke::new(1.4, if selected { TEAL } else { MUTED }),
    );
    if selected {
        p.circle_filled(rc, 3.8, TEAL);
    }

    let text_x = rect.left() + 38.0;
    p.text(
        Pos2::new(text_x, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        title,
        f_semi(12.5),
        if selected { TEXT } else { TEXT_SOFT },
    );
    let tag_font = f_semi(9.0);
    let tag_w = measure(&p, tag, &tag_font) + 14.0;
    let tag_rect = Rect::from_min_size(
        Pos2::new(
            text_x + measure(&p, title, &f_semi(12.5)) + 8.0,
            rect.top() + 8.0,
        ),
        Vec2::new(tag_w, 15.0),
    );
    let (tag_fg, tag_bg) = if tag == "Requires admin" || tag == "No VPN" {
        (YELLOW, YELLOW_SOFT)
    } else {
        (TEAL, TEAL_SOFT)
    };
    p.rect_filled(tag_rect, CornerRadius::same(4), tag_bg);
    p.text(
        tag_rect.center(),
        Align2::CENTER_CENTER,
        tag,
        tag_font,
        tag_fg,
    );

    if let Some(st) = status {
        let sf = f_semi(9.5);
        let sw = measure(&p, st, &sf) + 14.0;
        let sr = Rect::from_min_size(
            Pos2::new(rect.right() - 10.0 - sw, rect.top() + 8.0),
            Vec2::new(sw, 15.0),
        );
        p.rect_filled(sr, CornerRadius::same(4), GREEN_SOFT);
        p.text(sr.center(), Align2::CENTER_CENTER, st, sf, GREEN);
    }

    let desc_rect = Rect::from_min_max(
        Pos2::new(text_x, rect.top() + 28.0),
        Pos2::new(rect.right() - 12.0, rect.bottom() - 8.0),
    );
    let desc_font = f_reg(10.8);
    // Two-line wrap using layout with wrap width.
    let galley = p.layout(description.to_owned(), desc_font, MUTED, desc_rect.width());
    p.galley(desc_rect.min, galley, MUTED);

    if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vpn(mode: VpnModeUi) -> VpnUi {
        VpnUi {
            mode,
            ..Default::default()
        }
    }

    #[test]
    fn vpn_tab_phase_covers_direct_checking_disconnected_and_connected() {
        assert_eq!(vpn_tab_phase(&vpn(VpnModeUi::Direct)), VpnTabPhase::Direct);

        let mut checking = vpn(VpnModeUi::NordApp);
        checking.checking = true;
        assert_eq!(vpn_tab_phase(&checking), VpnTabPhase::Checking);

        let mut connecting = vpn(VpnModeUi::BuiltIn);
        connecting.wireguard_busy = true;
        assert_eq!(vpn_tab_phase(&connecting), VpnTabPhase::Checking);

        let disconnected = vpn(VpnModeUi::NordApp);
        assert_eq!(vpn_tab_phase(&disconnected), VpnTabPhase::NotConnected);

        let mut adapter_up = vpn(VpnModeUi::NordApp);
        adapter_up.adapter_name = Some("NordLynx".into());
        assert_eq!(vpn_tab_phase(&adapter_up), VpnTabPhase::Steps);

        let mut open = vpn(VpnModeUi::NordApp);
        open.gate_open = true;
        assert_eq!(vpn_tab_phase(&open), VpnTabPhase::Steps);

        let mut wg = vpn(VpnModeUi::BuiltIn);
        wg.wireguard_connected = true;
        assert_eq!(vpn_tab_phase(&wg), VpnTabPhase::Steps);
    }
}
