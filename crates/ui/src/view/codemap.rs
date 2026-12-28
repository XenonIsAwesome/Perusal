//! Interactive Mermaid / Draw.io style Code Map view for the review screen.
use super::*;
use perusal_app::codemap::{
    self, coverage_gradient_hsl, Camera, CoverageSource, Direction, EdgeKind, MapEdge, MapLayout,
    MapScope, NodeKind, NodeStatus,
};
use perusal_diff::symbols::SymbolKind;

fn cov_hsla(ratio: f32, dark: bool) -> gpui::Hsla {
    let (h, s, l) = coverage_gradient_hsl(ratio, dark);
    gpui::hsla(h, s, l, 1.0)
}

fn status_colors(status: NodeStatus, p: &Pal) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    // (stripe/accent, border, fill)
    match status {
        NodeStatus::Unchanged => (p.muted, p.border, p.surface),
        NodeStatus::Added => (p.success, p.success, p.success.opacity(0.14)),
        NodeStatus::Modified => (p.warn, p.warn, p.warn.opacity(0.16)),
        NodeStatus::Removed => (p.danger, p.danger, p.danger.opacity(0.14)),
    }
}

fn build_edge_path(
    e: &MapEdge,
    cam: Camera,
    ox: f32,
    oy: f32,
    width: f32,
    dashed: bool,
) -> Option<(gpui::Path<gpui::Pixels>, gpui::Path<gpui::Pixels>)> {
    let to_pt = |(wx, wy): (f32, f32)| -> gpui::Point<gpui::Pixels> {
        let (sx, sy) = cam.world_to_screen(wx, wy);
        point(px(ox + sx), px(oy + sy))
    };
    let p0 = to_pt(e.p0);
    let c1 = to_pt(e.c1);
    let c2 = to_pt(e.c2);
    let p1 = to_pt(e.p1);

    let mut stroke = gpui::PathBuilder::stroke(px(width));
    if dashed {
        stroke = stroke.dash_array(&[px(5.0), px(4.0)]);
    }
    stroke.move_to(p0);
    stroke.cubic_bezier_to(p1, c1, c2);
    let line = stroke.build().ok()?;

    // Arrowhead oriented along the ending tangent (p1 - c2).
    let (p1x, p1y): (f32, f32) = (p1.x.into(), p1.y.into());
    let (c2x, c2y): (f32, f32) = (c2.x.into(), c2.y.into());
    let (mut dx, mut dy) = (p1x - c2x, p1y - c2y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        let (p0x, p0y): (f32, f32) = (p0.x.into(), p0.y.into());
        dx = p1x - p0x;
        dy = p1y - p0y;
    }
    let len = (dx * dx + dy * dy).sqrt().max(1e-3);
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);
    let ah = (8.0 * cam.zoom.clamp(0.55, 1.35)).max(5.0);
    let aw = ah * 0.48;
    let base = point(px(p1x - ux * ah), px(p1y - uy * ah));
    let left = point(px(f32::from(base.x) + nx * aw), px(f32::from(base.y) + ny * aw));
    let right = point(px(f32::from(base.x) - nx * aw), px(f32::from(base.y) - ny * aw));

    let mut arrow_b = gpui::PathBuilder::fill();
    arrow_b.move_to(p1);
    arrow_b.line_to(left);
    arrow_b.line_to(right);
    arrow_b.close();
    let arrow = arrow_b.build().ok()?;
    Some((line, arrow))
}

impl View {
    pub(super) fn current_map_key(&self) -> (String, String, Option<Vec<String>>) {
        let (old_rev, new_rev) = self.diff_revs();
        let scope = self.m.vm.commit_scope.as_ref().map(|s| {
            let mut v: Vec<String> = s.iter().cloned().collect();
            v.sort();
            v
        });
        (old_rev, new_rev, scope)
    }

    pub(super) fn invalidate_map(&mut self) {
        self.map_key = None;
        self.map_data = None;
        self.map_layout = None;
        self.map_hover = None;
    }

    pub(super) fn sync_map_flags(&mut self) {
        if let Some(arc) = &self.map_data {
            let mut d = (**arc).clone();
            let vis: HashSet<usize> = self.m.vm.visible.iter().copied().collect();
            d.sync_flags(&self.m.vm.files, &vis);
            self.map_data = Some(Arc::new(d));
            self.relayout_map();
        }
    }

    pub(super) fn ensure_map_loaded(&mut self, cx: &mut Context<Self>) {
        let key = self.current_map_key();
        if self.map_key.as_ref() == Some(&key) {
            if self.map_data.is_some() && self.map_layout.is_none() {
                self.relayout_map();
            }
            return;
        }
        if self.map_loading {
            return;
        }
        self.map_loading = true;
        self.map_key = Some(key.clone());
        let (old_rev, new_rev, _) = key;
        let repo = self.m.repo.clone();
        let title = self.m.title.clone();
        let files = self.m.vm.files.clone();
        let visible: HashSet<usize> = self.m.vm.visible.iter().copied().collect();
        let scope = self.m.vm.commit_scope.clone();
        let task = cx.background_executor().spawn(async move {
            codemap::load_map_data(
                &repo,
                &old_rev,
                &new_rev,
                &title,
                &files,
                &visible,
                scope.as_ref(),
            )
        });
        cx.spawn(async move |this, cx| {
            let data = task.await;
            let _ = this.update(cx, |t, cx| {
                t.map_loading = false;
                t.map_data = Some(Arc::new(data));
                t.map_hover = None;
                t.relayout_map();
                t.map_needs_fit = true;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn relayout_map(&mut self) {
        if let Some(data) = &self.map_data {
            let layout = codemap::build_layout(data, &self.map_opts);
            self.map_layout = Some(layout);
            if self.find_open && self.page == Page::Map {
                self.recompute_find();
            }
        }
    }

    pub(super) fn fit_map(&mut self) {
        let Some(layout) = &self.map_layout else {
            return;
        };
        let b = self.b_map.get();
        let (vw, vh): (f32, f32) = (b.size.width.into(), b.size.height.into());
        if vw < 20.0 || vh < 20.0 {
            self.map_needs_fit = true;
            return;
        }
        self.map_cam.fit(layout.width, layout.height, vw, vh, 36.0);
        self.map_needs_fit = false;
    }

    pub(super) fn map_zoom_at(&mut self, factor: f32, win_x: f32, win_y: f32) {
        let b = self.b_map.get();
        let (cx, cy) = (win_x - f32::from(b.origin.x), win_y - f32::from(b.origin.y));
        self.map_cam.zoom_at(factor, cx, cy);
        self.map_needs_fit = false;
    }

    pub(super) fn goto_map_target(
        &mut self,
        fi: usize,
        line_target: Option<(u32, bool)>,
        cx: &mut Context<Self>,
    ) {
        if !self.m.vm.visible.contains(&fi) {
            self.note(
                NKind::Info,
                format!(
                    "{} is hidden by the current filter. Clear the filter to open it.",
                    self.m.vm.files[fi].path
                ),
                None,
            );
            self.flush(cx);
            return;
        }
        self.page = Page::Code;
        self.m.vm.select_file(fi);
        self.pending_scroll_line = line_target.map(|(l, is_old)| (fi, l, is_old));
        self.reload();
        cx.notify();
    }

    pub(super) fn map_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_map_loaded(cx);
        if self.map_needs_fit {
            self.fit_map();
        }
        let p = self.pal;
        let mono = self.fonts.mono.clone();
        let counts = self
            .map_layout
            .as_ref()
            .map(|l| l.counts)
            .unwrap_or_default();

        let status_filter = self.map_opts.status_filter.clone();
        let legend = |id: &'static str, status: NodeStatus, count: usize, color: gpui::Hsla| {
            let selected = status_filter.contains(&status);
            let dimmed = !status_filter.is_empty() && !selected;
            div()
                .id(id)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.0))
                .px_2()
                .py(px(2.0))
                .rounded_full()
                .border_1()
                .when(!selected, |d| d.bg(color.opacity(0.14)).border_color(color.opacity(0.5)))
                .when(selected, |d| d.bg(color.opacity(0.32)).border_color(color))
                .when(dimmed, |d| d.opacity(0.4))
                .hover(move |s| s.bg(color.opacity(0.24)))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(div().size(px(8.0)).rounded_full().bg(color))
                .child(format!("{} ({count})", status.label()))
                .when(selected, |d| d.child(icon(ic::CHECK, 11.0, color)))
        };
        let legend_chip = |this: &mut Self, id: &'static str, status: NodeStatus, count: usize, color: gpui::Hsla, cx: &mut Context<Self>| {
            let tip_txt = if this.map_opts.status_filter.contains(&status) {
                format!("Showing {} files. Click to remove from the filter.", status.label().to_lowercase())
            } else {
                format!("Click to show only {} files (click others to add them).", status.label().to_lowercase())
            };
            tip(
                legend(id, status, count, color).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.map_opts.status_filter.remove(&status) {
                        this.map_opts.status_filter.insert(status);
                        if status == NodeStatus::Unchanged && this.map_opts.scope == MapScope::ChangedOnly {
                            this.map_opts.scope = MapScope::FullCodebase;
                        }
                    }
                    this.relayout_map();
                    this.map_needs_fit = true;
                    cx.notify();
                })),
                tip_txt,
                &p,
            )
        };
        let chip_unchanged = legend_chip(self, "map-legend-unchanged", NodeStatus::Unchanged, counts.unchanged, p.muted, cx);
        let chip_added = legend_chip(self, "map-legend-added", NodeStatus::Added, counts.added, p.success, cx);
        let chip_modified = legend_chip(self, "map-legend-modified", NodeStatus::Modified, counts.modified, p.warn, cx);
        let chip_removed = legend_chip(self, "map-legend-removed", NodeStatus::Removed, counts.removed, p.danger, cx);
        let has_status_filter = !status_filter.is_empty();

        let seg_txt = |id: &'static str, label: &'static str, on: bool| {
            kit::seg_cell(id, label, on, &p)
        };

        let show_syms = self.map_opts.show_symbols;
        let show_tests = self.map_opts.show_tests;
        let show_cov = self.map_opts.show_coverage;
        let scope = self.map_opts.scope;
        let dir_td = self.map_opts.direction == Direction::TD;

        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py(px(7.0))
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                div()
                    .when(scope == MapScope::ChangedOnly && !has_status_filter, |d| d.opacity(0.45))
                    .child(chip_unchanged),
            )
            .child(chip_added)
            .child(chip_modified)
            .child(chip_removed)
            .when(has_status_filter, |d| {
                d.child(
                    div()
                        .id("map-legend-clear")
                        .px_2()
                        .py(px(2.0))
                        .rounded_full()
                        .text_xs()
                        .text_color(p.muted)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover).text_color(p.fg))
                        .child("Show all")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.map_opts.status_filter.clear();
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                seg_box(&p)
                    .child(seg_txt("map-files", "Files", !show_syms).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.show_symbols = false;
                            this.map_opts.expanded_files.clear();
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        },
                    )))
                    .child(seg_txt("map-syms", "Symbols", show_syms).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.show_symbols = true;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        },
                    ))),
            )
            .child(
                seg_box(&p)
                    .child(seg_txt("map-full", "Full repo", scope == MapScope::FullCodebase).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.scope = MapScope::FullCodebase;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        },
                    )))
                    .child(seg_txt("map-focus", "Neighbors", scope == MapScope::ChangedAndNeighbors).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.map_opts.scope = MapScope::ChangedAndNeighbors;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        }),
                    ))
                    .child(seg_txt("map-changed-only", "Changed only", scope == MapScope::ChangedOnly).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.map_opts.scope = MapScope::ChangedOnly;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                seg_box(&p)
                    .child(seg_txt("map-tests", "Tests", show_tests).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.show_tests = !this.map_opts.show_tests;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        },
                    )))
                    .child(seg_txt("map-cov", "Coverage", show_cov).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.show_coverage = !this.map_opts.show_coverage;
                            cx.notify();
                        },
                    ))),
            )
            .child(
                seg_box(&p)
                    .child(seg_txt("map-lr", "LR", !dir_td).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.direction = Direction::LR;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        },
                    )))
                    .child(seg_txt("map-td", "TD", dir_td).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.map_opts.direction = Direction::TD;
                            this.relayout_map();
                            this.map_needs_fit = true;
                            cx.notify();
                        },
                    ))),
            )
            .child(
                icon_btn(
                    "map-expand-all",
                    ic::UNFOLD_MORE,
                    "Expand all unchanged folders",
                    Btn::Ghost,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(data) = &this.map_data {
                        let dirs = collect_all_dir_paths(&data.all_paths);
                        this.map_opts.expanded_dirs.extend(dirs);
                        this.map_opts.collapsed_dirs.clear();
                        this.relayout_map();
                        this.map_needs_fit = true;
                    }
                    cx.notify();
                })),
            )
            .child(
                icon_btn(
                    "map-collapse-all",
                    ic::UNFOLD_LESS,
                    "Collapse unchanged folders",
                    Btn::Ghost,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.map_opts.expanded_dirs.clear();
                    this.map_opts.expanded_buckets.clear();
                    this.relayout_map();
                    this.map_needs_fit = true;
                    cx.notify();
                })),
            )
            .child(
                icon_btn(
                    "map-mermaid",
                    ic::CONTENT_COPY,
                    "Copy diagram as Mermaid markup",
                    Btn::Secondary,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(layout) = &this.map_layout {
                        let mm = layout.to_mermaid(this.map_opts.direction);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(mm));
                        this.note(NKind::Success, "Copied Mermaid diagram to clipboard.", None);
                        this.flush(cx);
                    }
                    cx.notify();
                })),
            );

        let body: AnyElement = if self.map_loading && self.map_layout.is_none() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(p.muted)
                .child(kit::spinner(&p, 20.0))
                .child("Building code map…")
                .into_any_element()
        } else if let Some(layout) = self.map_layout.clone() {
            self.map_canvas(layout, p, mono, cx)
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.muted)
                .child("No files to map.")
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }

    fn map_canvas(
        &mut self,
        layout: MapLayout,
        p: Pal,
        mono: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cam = self.map_cam;
        let vb = self.b_map.get();
        let (vw, vh): (f32, f32) = (vb.size.width.into(), vb.size.height.into());
        let cull = vw > 20.0 && vh > 20.0;
        let in_view = |sx: f32, sy: f32, sw: f32, sh: f32| -> bool {
            if !cull {
                return true;
            }
            sx + sw >= -40.0 && sy + sh >= -40.0 && sx <= vw + 40.0 && sy <= vh + 40.0
        };

        let hover = self.map_hover;
        let dark = self.theme.dark;
        let show_cov = self.map_opts.show_coverage;
        let show_tests = self.map_opts.show_tests;
        let find_cur_node: Option<usize> = if self.find_open && self.page == Page::Map {
            self.find_hits.get(self.find_cur).map(|h| h.row)
        } else {
            None
        };
        let find_nodes: HashSet<usize> = if self.find_open && self.page == Page::Map {
            self.find_hits.iter().map(|h| h.row).collect()
        } else {
            HashSet::new()
        };

        // Background dot grid + bezier edges with arrowheads
        let edges_for_paint = layout.edges.clone();
        let grid_color = p.border.opacity(0.45);
        let bg_canvas = gpui::canvas(
            |b, _, _| b,
            move |bounds, _, window, _| {
                let ox: f32 = bounds.origin.x.into();
                let oy: f32 = bounds.origin.y.into();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    // Draw.io style dot grid
                    let step = 24.0 * cam.zoom;
                    if step >= 10.0 {
                        let start_x = cam.pan_x.rem_euclid(step);
                        let start_y = cam.pan_y.rem_euclid(step);
                        let r = (1.5 * cam.zoom.clamp(0.7, 1.3)).max(1.0);
                        let mut y = start_y;
                        while y < bh {
                            let mut x = start_x;
                            while x < bw {
                                let qb = gpui::Bounds {
                                    origin: point(px(ox + x), px(oy + y)),
                                    size: gpui::size(px(r), px(r)),
                                };
                                window.paint_quad(gpui::fill(qb, grid_color));
                                x += step;
                            }
                            y += step;
                        }
                    }

                    // Edges
                    for e in &edges_for_paint {
                        let active = hover.map(|h| h == e.from || h == e.to).unwrap_or(false);
                        let color = if active {
                            if e.kind == EdgeKind::Tests { p.ai } else { p.accent }
                        } else if e.kind == EdgeKind::Tests {
                            p.ai.opacity(if hover.is_some() { 0.25 } else { 0.72 })
                        } else if e.kind == EdgeKind::Hierarchy {
                            p.muted.opacity(0.38)
                        } else if e.status.is_changed() {
                            match e.status {
                                NodeStatus::Added => p.success.opacity(0.72),
                                NodeStatus::Removed => p.danger.opacity(0.72),
                                _ => p.warn.opacity(0.72),
                            }
                        } else if hover.is_some() {
                            p.muted.opacity(0.18)
                        } else {
                            p.muted.opacity(0.45)
                        };
                        let w = if active { 2.4 } else { 1.45 };
                        let dashed = matches!(e.kind, EdgeKind::Call | EdgeKind::Tests);
                        if let Some((line, arrow)) = build_edge_path(e, cam, ox, oy, w, dashed) {
                            window.paint_path(line, color);
                            window.paint_path(arrow, color);
                        }
                    }
                });
            },
        )
        .absolute()
        .size_full();

        // Subgraph containers (directories and expanded symbol files)
        let mut group_els: Vec<AnyElement> = Vec::new();
        for (gi, g) in layout.groups.iter().enumerate() {
            let (sx, sy) = cam.world_to_screen(g.x, g.y);
            let (sw, sh) = (g.w * cam.zoom, g.h * cam.zoom);
            if !in_view(sx, sy, sw, sh) {
                continue;
            }
            let (stripe, border_col, _) = status_colors(g.status, &p);
            let is_file = g.is_file_group;
            let g_is_test = g.test_kind.is_some();
            let g_cov = (show_cov && is_file && !g_is_test && g.status != NodeStatus::Removed)
                .then_some(g.coverage)
                .flatten();
            let g_border = if let Some(cov) = g_cov {
                cov_hsla(cov.ratio, dark)
            } else if g_is_test {
                p.ai.opacity(0.8)
            } else {
                border_col.opacity(0.65)
            };
            let g_path = g.path.clone();
            let g_path_tog = g.path.clone();
            let fi = g.fi;
            let fill_col = match g.status {
                NodeStatus::Unchanged => p.surface.opacity(0.55),
                NodeStatus::Added => p.success.opacity(0.06),
                NodeStatus::Modified => p.warn.opacity(0.07),
                NodeStatus::Removed => p.danger.opacity(0.06),
            };
            let hdr_h = (28.0 * cam.zoom).max(18.0);
            let show_text = cam.zoom >= 0.32;
            let font_sz = (12.0 * cam.zoom).clamp(9.0, 14.0);
            let count_txt = if is_file {
                format!("+{} −{}", g.additions, g.deletions)
            } else if g.changed_count > 0 {
                format!("{}/{}", g.changed_count, g.file_count)
            } else {
                format!("{}", g.file_count)
            };

            let hdr = div()
                .id(("mg-hdr", gi))
                .w_full()
                .h(px(hdr_h))
                .px(px((8.0 * cam.zoom).max(4.0)))
                .flex()
                .items_center()
                .gap(px((5.0 * cam.zoom).max(2.0)))
                .bg(fill_col)
                .border_b_1()
                .border_color(border_col.opacity(0.35))
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover.opacity(0.7)))
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_file {
                        if let Some(fidx) = fi {
                            this.goto_map_target(fidx, None, cx);
                        }
                    } else {
                        if this.map_opts.expanded_dirs.contains(&g_path) {
                            this.map_opts.expanded_dirs.remove(&g_path);
                        } else if !this.map_opts.collapsed_dirs.remove(&g_path) {
                            this.map_opts.collapsed_dirs.insert(g_path.clone());
                        }
                        this.relayout_map();
                        cx.notify();
                    }
                }))
                .when(show_text, |d| {
                    d.child(
                        div()
                            .id(("mg-col", gi))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if is_file {
                                    if this.map_opts.expanded_files.contains(&g_path_tog) {
                                        this.map_opts.expanded_files.remove(&g_path_tog);
                                    } else {
                                        this.map_opts.show_symbols = false;
                                        this.map_opts.expanded_files.remove(&g_path_tog);
                                    }
                                    this.relayout_map();
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .child(icon(ic::EXPAND_MORE, (14.0 * cam.zoom).clamp(10.0, 16.0), stripe)),
                    )
                    .child(icon(
                        if is_file { ic::CODE } else { ic::FOLDER_OPEN },
                        (14.0 * cam.zoom).clamp(10.0, 16.0),
                        stripe,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_size(px(font_sz))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(g.label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px((10.0 * cam.zoom).clamp(8.0, 12.0)))
                            .text_color(p.muted)
                            .child(count_txt),
                    )
                });

            let tip_text = if is_file {
                let cov_line = match g.coverage {
                    Some(c) if c.source == CoverageSource::Report => format!("\nCoverage: {}% (local report · {} tests, {} updated)", c.pct(), c.test_count, c.tests_changed),
                    Some(c) if c.test_count == 0 => "\nStatic coverage: 0% (no linked tests found)".to_string(),
                    Some(c) => format!("\nStatic coverage: {}% ({}/{} symbols · {} tests, {} updated)", c.pct(), c.covered_symbols, c.total_symbols, c.test_count, c.tests_changed),
                    None => String::new(),
                };
                format!("{}\n{} (+{} −{}){}\nClick header to open diff", g.path, g.status.label(), g.additions, g.deletions, cov_line)
            } else {
                format!("{}/\n{} ({} changed of {} files)\nClick to collapse", g.path, g.status.label(), g.changed_count, g.file_count)
            };

            group_els.push(
                div()
                    .id(("mg", gi))
                    .absolute()
                    .left(px(sx))
                    .top(px(sy))
                    .w(px(sw))
                    .h(px(sh))
                    .rounded_md()
                    .border_1()
                    .when(g_cov.is_some(), |d| d.border_2())
                    .border_color(g_border)
                    .when((!is_file && g.status == NodeStatus::Unchanged) || g_is_test, |d| d.border_dashed())
                    .bg(fill_col)
                    .overflow_hidden()
                    .child(tip(hdr, tip_text, &p))
                    .into_any_element(),
            );
        }

        // Clickable nodes (files, symbols, collapsed dirs, buckets)
        let mut node_els: Vec<AnyElement> = Vec::new();
        for (ni, n) in layout.nodes.iter().enumerate() {
            let (sx, sy) = cam.world_to_screen(n.x, n.y);
            let (sw, sh) = (n.w * cam.zoom, n.h * cam.zoom);
            if !in_view(sx, sy, sw, sh) {
                continue;
            }
            let (stripe, border_col, bg_col) = status_colors(n.status, &p);
            let is_test = n.test_kind.is_some() || matches!(n.kind, NodeKind::Symbol(SymbolKind::Test));
            let node_cov = (show_cov
                && !is_test
                && n.status != NodeStatus::Removed
                && !matches!(n.kind, NodeKind::Bucket))
            .then_some(n.coverage)
            .flatten();
            let cov_color = node_cov.map(|c| cov_hsla(c.ratio, dark));
            let is_hov = hover == Some(ni);
            let is_find_cur = find_cur_node == Some(ni);
            let is_find = find_nodes.contains(&ni);
            let ring_col = if is_find_cur {
                p.accent
            } else if is_find {
                p.warn
            } else if is_hov {
                p.accent
            } else if let Some(cc) = cov_color {
                cc
            } else if is_test {
                p.ai.opacity(0.8)
            } else {
                border_col
            };
            let show_label = cam.zoom >= 0.28;
            let show_sub = cam.zoom >= 0.55;
            let label_sz = (12.0 * cam.zoom).clamp(8.5, 14.0);
            let sub_sz = (10.0 * cam.zoom).clamp(7.5, 12.0);
            let stripe_w = (4.0 * cam.zoom).max(2.0);

            let node_icon = if is_test {
                ic::CHECK_CIRCLE
            } else {
                match n.kind {
                    NodeKind::Module => ic::FOLDER,
                    NodeKind::Bucket => ic::UNFOLD_MORE,
                    NodeKind::File => match n.status {
                        NodeStatus::Added => ic::ADD,
                        NodeStatus::Modified => ic::EDIT,
                        NodeStatus::Removed => ic::REMOVE,
                        NodeStatus::Unchanged => ic::DESCRIPTION,
                    },
                    NodeKind::Symbol(_) => ic::CODE,
                }
            };

            let cov_tip = match n.coverage.filter(|_| !is_test) {
                Some(c) if c.source == CoverageSource::Report => {
                    format!("\nCoverage: {}% (local report · {} tests, {} updated)", c.pct(), c.test_count, c.tests_changed)
                }
                Some(c) if matches!(n.kind, NodeKind::Symbol(_)) => {
                    format!("\nStatic symbol coverage: {}%", c.pct())
                }
                Some(c) if c.test_count == 0 => {
                    "\nStatic coverage: 0% (no linked tests found)".to_string()
                }
                Some(c) => {
                    format!("\nStatic coverage: {}% ({}/{} symbols · {} tests, {} updated)", c.pct(), c.covered_symbols, c.total_symbols, c.test_count, c.tests_changed)
                }
                None => String::new(),
            };
            let test_tip = n
                .test_kind
                .map(|tk| format!("\n{}", tk.description()))
                .unwrap_or_default();

            let tip_text = match n.kind {
                NodeKind::File if n.fi.is_some() => format!(
                    "{}{}\n{} (+{} −{}){}\nClick to jump to diff",
                    n.path,
                    test_tip,
                    n.status.label(),
                    n.additions,
                    n.deletions,
                    cov_tip
                ),
                NodeKind::File => format!("{}{}\nUnchanged in this merge request{}", n.path, test_tip, cov_tip),
                NodeKind::Symbol(sk) => {
                    let ln = n
                        .line_target
                        .map(|(l, old)| if old { format!(" (old line {l})") } else { format!(" (line {l})") })
                        .unwrap_or_default();
                    format!("{} {} in {}{}\n{}{}{}\nClick to jump to diff", sk.badge(), n.label, n.path, test_tip, n.status.label(), ln, cov_tip)
                }
                NodeKind::Module if n.path.is_empty() => format!("{}\n{}", n.label, n.sublabel),
                NodeKind::Module => format!("{}/{}\n{}{}\nClick to expand / collapse", n.path, test_tip, n.sublabel, cov_tip),
                NodeKind::Bucket => format!("{}\nClick to show all unchanged files", n.label),
            };

            let kind = n.kind;
            let fi = n.fi;
            let line_target = n.line_target;
            let path = n.path.clone();
            let path_sym = n.path.clone();
            let label = n.label.clone();
            let sublabel = n.sublabel.clone();
            let has_syms = n.has_symbols && kind == NodeKind::File && cam.zoom >= 0.55;
            let removed = n.status == NodeStatus::Removed;
            let viewed = n.viewed;
            let filtered_out = n.filtered_out;
            let test_badge_label = n.test_kind.map(|tk| tk.label());
            let show_pill = cam.zoom >= 0.52;
            let node_status = n.status;

            let card = div()
                .id(("mn", ni))
                .absolute()
                .left(px(sx))
                .top(px(sy))
                .w(px(sw))
                .h(px(sh))
                .flex()
                .items_center()
                .rounded_md()
                .border_1()
                .when(is_hov || is_find_cur || cov_color.is_some(), |d| d.border_2())
                .when(is_test && !is_hov && !is_find_cur, |d| d.border_dashed())
                .border_color(ring_col)
                .bg(if is_hov { p.hover } else { bg_col })
                .when(filtered_out, |d| d.opacity(0.55))
                .shadow_sm()
                .overflow_hidden()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    if *h {
                        this.map_hover = Some(ni);
                    } else if this.map_hover == Some(ni) {
                        this.map_hover = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _, _, cx| match kind {
                    NodeKind::File | NodeKind::Symbol(_) => {
                        if let Some(fidx) = fi {
                            this.goto_map_target(fidx, line_target, cx);
                        } else {
                            this.note(
                                NKind::Info,
                                format!("{path} is unchanged in this merge request."),
                                None,
                            );
                            this.flush(cx);
                            cx.notify();
                        }
                    }
                    NodeKind::Module if !path.is_empty() => {
                        if this.map_opts.expanded_dirs.contains(&path) {
                            this.map_opts.expanded_dirs.remove(&path);
                        } else if this.map_opts.collapsed_dirs.contains(&path) {
                            this.map_opts.collapsed_dirs.remove(&path);
                        } else {
                            this.map_opts.expanded_dirs.insert(path.clone());
                        }
                        this.relayout_map();
                        cx.notify();
                    }
                    NodeKind::Bucket => {
                        this.map_opts.expanded_buckets.insert(path.clone());
                        this.relayout_map();
                        cx.notify();
                    }
                    _ => {}
                }))
                .child(div().w(px(stripe_w)).h_full().flex_none().bg(stripe))
                .when(show_label, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px((6.0 * cam.zoom).max(2.0)))
                            .px(px((7.0 * cam.zoom).max(3.0)))
                            .flex_1()
                            .min_w_0()
                            .child(icon(node_icon, (14.0 * cam.zoom).clamp(9.0, 16.0), if is_test { p.ai } else { stripe }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(mono.clone())
                                            .text_size(px(label_sz))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if removed { p.danger } else { p.fg })
                                            .when(removed, |x| x.line_through())
                                            .child(label),
                                    )
                                    .when(show_sub && !sublabel.is_empty(), |x| {
                                        x.child(
                                            div()
                                                .truncate()
                                                .text_size(px(sub_sz))
                                                .text_color(p.muted)
                                                .child(sublabel),
                                        )
                                    }),
                            )
                            .when_some(test_badge_label.filter(|_| show_pill), |x, lbl| {
                                x.child(
                                    div()
                                        .flex_none()
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .text_size(px((9.0 * cam.zoom).clamp(7.5, 10.5)))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.ai)
                                        .bg(p.ai.opacity(0.16))
                                        .child(lbl),
                                )
                            })
                            .when_some(node_cov.zip(cov_color).filter(|_| show_pill), |x, (cov, cc)| {
                                let txt = if cov.test_count == 0 && node_status.is_changed() && kind == NodeKind::File {
                                    "0%!".to_string()
                                } else if kind == NodeKind::File && cov.test_count > 0 {
                                    format!("{}% · {}t", cov.pct(), cov.test_count)
                                } else {
                                    format!("{}%", cov.pct())
                                };
                                x.child(
                                    div()
                                        .flex_none()
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .text_size(px((9.0 * cam.zoom).clamp(7.5, 10.5)))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cc)
                                        .bg(cc.opacity(0.15))
                                        .child(txt),
                                )
                            })
                            .when(viewed && cam.zoom >= 0.5, |x| {
                                x.child(
                                    div()
                                        .size(px(14.0))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(p.success)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(ic::CHECK, 10.0, gpui::white())),
                                )
                            })
                            .when(has_syms, |x| {
                                x.child(
                                    tip(
                                        div()
                                            .id(("msym", ni))
                                            .size(px(18.0))
                                            .flex_none()
                                            .rounded_sm()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(move |s| s.bg(p.hover))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.map_opts.expanded_files.remove(&path_sym) {
                                                    this.map_opts.expanded_files.insert(path_sym.clone());
                                                }
                                                this.relayout_map();
                                                cx.stop_propagation();
                                                cx.notify();
                                            }))
                                            .child(icon(ic::ACCOUNT_TREE, 13.0, p.muted)),
                                        "Expand symbols in this file",
                                        &p,
                                    ),
                                )
                            }),
                    )
                });

            node_els.push(tip(card, tip_text, &p).into_any_element());
        }

        let zoom_pct = format!("{}%", (cam.zoom * 100.0).round() as u32);
        let controls = div()
            .absolute()
            .bottom(px(14.0))
            .right(px(16.0))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_lg()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                icon_btn("map-zout", ic::REMOVE, "Zoom out", Btn::Ghost, &p).on_click(cx.listener(
                    |this, _, _, cx| {
                        let b = this.b_map.get();
                        let (cx_w, cy_w) = (
                            f32::from(b.origin.x) + f32::from(b.size.width) * 0.5,
                            f32::from(b.origin.y) + f32::from(b.size.height) * 0.5,
                        );
                        this.map_zoom_at(1.0 / 1.2, cx_w, cy_w);
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .w(px(46.0))
                    .text_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.fg)
                    .child(zoom_pct),
            )
            .child(
                icon_btn("map-zin", ic::ADD, "Zoom in", Btn::Ghost, &p).on_click(cx.listener(
                    |this, _, _, cx| {
                        let b = this.b_map.get();
                        let (cx_w, cy_w) = (
                            f32::from(b.origin.x) + f32::from(b.size.width) * 0.5,
                            f32::from(b.origin.y) + f32::from(b.size.height) * 0.5,
                        );
                        this.map_zoom_at(1.2, cx_w, cy_w);
                        cx.notify();
                    },
                )),
            )
            .child(div().w(px(1.0)).h(px(18.0)).bg(p.border))
            .child(
                icon_text_btn("map-fit", ic::FULLSCREEN, "Fit", Btn::Secondary, &p).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.fit_map();
                        cx.notify();
                    }),
                ),
            );

        let hint = div()
            .absolute()
            .bottom(px(14.0))
            .left(px(16.0))
            .flex()
            .flex_col()
            .gap_1()
            .when(show_cov || show_tests, |d| {
                let mut bar = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(4.0))
                    .rounded_md()
                    .bg(p.surface.opacity(0.92))
                    .border_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.muted);
                if show_cov {
                    let swatches: Vec<_> = [0.0f32, 0.17, 0.33, 0.5, 0.67, 0.83, 1.0]
                        .into_iter()
                        .map(|r| div().w(px(14.0)).h(px(8.0)).bg(cov_hsla(r, dark)))
                        .collect();
                    bar = bar
                        .child("Outline = coverage:")
                        .child("0%")
                        .child(div().flex().rounded_sm().overflow_hidden().children(swatches))
                        .child("100%");
                }
                if show_cov && show_tests {
                    bar = bar.child("·");
                }
                if show_tests {
                    bar = bar
                        .child(div().w(px(14.0)).h(px(8.0)).rounded_sm().border_1().border_dashed().border_color(p.ai))
                        .child("Tests / QA");
                }
                d.child(bar)
            })
            .child(
                div()
                    .px_3()
                    .py(px(5.0))
                    .rounded_md()
                    .bg(p.surface.opacity(0.9))
                    .border_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.muted)
                    .child("Drag to pan · Scroll to zoom · Double-click to fit · Click a colored part to view its diff"),
            );

        div()
            .id("map-viewport")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(p.bg)
            .cursor(if self.map_pan_drag.is_some() {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        this.fit_map();
                    } else {
                        this.map_pan_drag = Some((
                            ev.position.x.into(),
                            ev.position.y.into(),
                            this.map_cam.pan_x,
                            this.map_cam.pan_y,
                        ));
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                let dy: f32 = ev.delta.pixel_delta(px(24.0)).y.into();
                if dy.abs() > 0.1 {
                    let factor = (1.0 + dy * 0.0025).clamp(0.8, 1.25);
                    this.map_zoom_at(factor, ev.position.x.into(), ev.position.y.into());
                    cx.notify();
                }
            }))
            .child(kit::bounds_probe(&self.b_map))
            .child(bg_canvas)
            .children(group_els)
            .children(node_els)
            .child(hint)
            .child(controls)
            .into_any_element()
    }
}

fn collect_all_dir_paths(paths: &[String]) -> Vec<String> {
    let mut set: HashSet<String> = HashSet::new();
    for p in paths {
        let mut parts = p.split('/').peekable();
        let mut cur = String::new();
        while let Some(seg) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            if !cur.is_empty() {
                cur.push('/');
            }
            cur.push_str(seg);
            set.insert(cur.clone());
        }
    }
    set.into_iter().collect()
}
