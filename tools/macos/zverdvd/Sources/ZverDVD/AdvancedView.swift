import ZverCore
import SwiftUI

/// Everything, on every Mac, whatever the main window offers there: the four modes; and for all but the first the pad, the
/// console, the sizes, the folders of the caches and of Wine, the presets and the profile's list. "Balanced" takes none of
/// these, and they are then locked.
struct AdvancedView: View {
    @Bindable var model: LauncherModel
    var openFlags: () -> Void
    @State private var benchmarkOpen = false
    @State private var search = ""

    var body: some View {
        let t = model.t
        Within(most: model.room) { content(t) }
            .dressed()
            .environment(\.locale, model.lang.locale)
            .sheet(isPresented: $benchmarkOpen) { BenchmarkView(run: model.benchmark) }
    }

    private func content(_ t: Loc) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            MacHeader(mac: model.mac, t: t)
            HStack(spacing: 14) {
                Text(t("main.mode"))
                Choice(options: PlayMode.allCases.filter(model.has).map { ($0, $0.title) }, chosen: model.mode) { model.chooseByHand($0) }
                    .disabled(model.running)
                    .accessibilityElement(children: .contain).accessibilityLabel(t("main.mode"))
                // (Of "Ultra" and "Quality" alone: every Mac is offered the others.)
                if [.ultra, .max].contains(model.mode), !model.level.offer.modes.contains(.max) { Text(t("advanced.more")).foregroundStyle(Look.soft) }
                Spacer(minLength: 0)
                if !model.level.offer.parts.contains(.benchmark) { Button(t("main.benchmark")) { benchmarkOpen = true }.disabled(model.running) }
            }
            if model.settings.playNow {
                Text(t("advanced.locked", PlayMode.play.title)).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
            }
            // (On a low screen the list of switches is shorter; where that is not enough, all of it scrolls.)
            ViewThatFits(in: .vertical) {
                columns(t, list: 210)
                columns(t, list: 150)
                columns(t, list: 100)
                ScrollView { columns(t, list: 210) }
            }
        }
        .padding(16)
        .frame(minWidth: 1000)
    }

    private func columns(_ t: Loc, list: CGFloat) -> some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 12) {
                GroupBox("DualSense") {
                    Toggle(t("advanced.dualsense"), isOn: $model.settings.dualSense).help(t("main.dualsense.help"))
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                consoleBox(t)
                graphicsBox(t)
                TimeStepBox(model: model)
            }
            .frame(width: 450)
            .disabled(model.settings.playNow)
            VStack(alignment: .leading, spacing: 12) {
                pathsBox(t).disabled(model.settings.playNow)
                presetBox(t).disabled(model.settings.playNow)
                // (Only to be read, so in "Balanced" too.)
                profileBox(t, height: list)
            }
        }
    }

    /// What the script sets by itself on this Mac: the profile's list (the file the script reads), the script's rules and what
    /// the mode has over them, every switch with its value and a line on what it does, to be seen. A test compares the first two
    /// with a dry run of the script.
    private func profileBox(_ t: Loc, height: CGFloat) -> some View {
        let values = model.modeValues
        let rows = About.rows(values, texts: model.about, search: search, lang: model.lang)
        return GroupBox(t("main.profile.title", model.mode.title, values.count)) {
            VStack(alignment: .leading, spacing: 6) {
                TextField(t("flags.search"), text: $search).textFieldStyle(.roundedBorder).frame(width: 220)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 7) {
                        ForEach(rows) { row in
                            VStack(alignment: .leading, spacing: 1) {
                                Text("\(row.name)=\(row.value)").font(.system(.caption2, design: .monospaced))
                                if !row.text.isEmpty { Text(row.text).font(.caption).foregroundStyle(Look.soft) }
                            }
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                            .accessibilityElement(children: .combine)
                        }
                        if rows.isEmpty { Text(t("main.profile.none")).font(.caption).foregroundStyle(Look.dim) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: height)
            }
        }
    }

    // MARK: Console

    private func consoleBox(_ t: Loc) -> some View {
        // (In "Speed" the choice does nothing: what the game is told is shown, and the choice stays for the other modes.)
        let (told, speed) = (model.settings.consoleTold, model.mode == .speed)
        return GroupBox(t("console.title")) {
            VStack(alignment: .leading, spacing: 6) {
                Picker("", selection: speed ? .constant(told) : $model.settings.console) {
                    Text("Xbox Series S").tag("series-s")
                    Text("Xbox Series X").tag("series-x")
                }
                .pickerStyle(.radioGroup)
                .horizontalRadioGroupLayout()
                .labelsHidden()
                .disabled(speed)
                Text(speed ? t("console.note.speed", PlayMode.speed.title) : t(told == "series-x" ? "console.note.x" : "console.note.s"))
                    .font(.caption).foregroundStyle(told == "series-x" ? Look.amber : Look.dim)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // MARK: Graphics

    private func graphicsBox(_ t: Loc) -> some View {
        GroupBox(t("graphics.title")) {
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 6) {
                GridRow {
                    Text(t("graphics.output"))
                    Picker("", selection: $model.settings.output) {
                        Text(t("graphics.output.script", model.scriptOutput)).tag("")
                        ForEach(model.outputs, id: \.self) { Text($0).tag($0) }
                    }
                    .labelsHidden()
                    .help(t("graphics.output.help"))
                }
                GridRow {
                    Text(t("graphics.ui"))
                    Picker("", selection: $model.settings.uiSize) {
                        Text(model.scriptValues["VICTORY_UI_SIZE"].map { t("graphics.output.script", $0) } ?? t("graphics.ui.unset")).tag("")
                        ForEach(model.outputs, id: \.self) { Text($0).tag($0) }
                    }
                    .labelsHidden()
                    .help(t("graphics.ui.help"))
                }
                GridRow {
                    Text(t("graphics.render"))
                    Picker("", selection: $model.settings.renderSize) {
                        Text(model.ecoRender.map { t("graphics.output.script", $0) } ?? t("graphics.render.title_default")).tag("")
                        ForEach(model.renderOptions, id: \.self) { Text($0).tag($0) }
                    }
                    .labelsHidden().disabled(model.drawsWhole)
                    .help(t("graphics.render.help"))
                }
                GridRow {
                    Color.clear.frame(width: 1, height: 1)
                    Text(t(model.drawsWhole ? "graphics.render.series_x" : "graphics.render.experimental"))
                        .font(.caption).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
                }
                GridRow {
                    Text(t("main.framegen"))
                    Toggle("", isOn: $model.frameGen).labelsHidden().accessibilityLabel(t("main.framegen"))
                }
                GridRow {
                    Text(t("graphics.textures"))
                    Picker("", selection: $model.settings.mipDrop) {
                        Text(t("graphics.output.script", model.scriptMipDrop)).tag("")
                        Text(t("graphics.textures.0")).tag("0")
                        Text(t("graphics.textures.1")).tag("1")
                        Text(t("graphics.textures.2")).tag("2")
                        Text(t("graphics.textures.3")).tag("3")
                    }
                    .labelsHidden()
                    .help(t("graphics.textures.help"))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // MARK: Paths

    private func pathsBox(_ t: Loc) -> some View {
        GroupBox(t("paths.title")) {
            VStack(alignment: .leading, spacing: 8) {
                PathRow(t: t, title: t("paths.cache"), path: $model.settings.cacheDir,
                        wine: model.settings.cacheDir.isEmpty ? "" : Wine.path(model.settings.cacheDir, prefix: model.prefix),
                        placeholder: t("paths.cache.placeholder")) {
                    model.choose(file: false, start: model.settings.cacheDir)
                }
                Text(t("paths.cache.note")).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                // The Metal cache of the bridge (VICTORY_METAL_CACHE): a folder kept between runs.
                PathRow(t: t, title: t("paths.metal_cache"), path: $model.settings.metalCacheDir, wine: "",
                        placeholder: t("paths.metal_cache.placeholder")) {
                    model.choose(file: false, start: model.settings.metalCacheDir)
                }
                Text(metalCacheNote(t)).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                // The Wine prefix: the one a run uses is named, and whether it is there yet.
                PathRow(t: t, title: t("paths.prefix"), path: $model.settings.winePrefix, wine: "",
                        placeholder: t("paths.prefix.placeholder")) {
                    model.choose(file: false, start: model.settings.winePrefix)
                }
                Text(t(model.prefixExists ? "paths.prefix.note" : "paths.prefix.new", model.prefix))
                    .font(.caption).foregroundStyle(model.prefixExists ? Look.dim : Look.amber)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// Where the bridge's Metal cache is: the folder chosen, the launcher's own, or the cache folder above.
    private func metalCacheNote(_ t: Loc) -> String {
        if !model.settings.metalCacheDir.isEmpty { return t("paths.metal_cache.note") }
        return EnvBuilder.bridgeUsesCaches(of: model.settings, prefix: model.prefix)
            ? t("paths.metal_cache.in_caches") : t("paths.metal_cache.default", EnvBuilder.metalCacheDefault)
    }

    // MARK: Preset

    private func presetBox(_ t: Loc) -> some View {
        GroupBox(t("preset.title")) {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Picker("", selection: Binding(get: { model.currentPreset }, set: { model.apply(preset: $0) })) {
                        ForEach(model.catalog?.presets ?? [], id: \.id) { Text($0.title(model.lang)).tag($0.id) }
                    }
                    .labelsHidden()
                    .frame(width: 220)
                    Button(t("preset.extra_flags"), action: openFlags)
                    Spacer()
                    Text(t("preset.count", model.settings.flags.count)).font(.caption).foregroundStyle(.secondary)
                }
                if let p = model.catalog?.preset(model.currentPreset) {
                    Text(p.description(model.lang)).font(.caption).fixedSize(horizontal: false, vertical: true)
                    if p.provisional {
                        Label(t("preset.provisional"), systemImage: "exclamationmark.triangle")
                            .font(.caption).foregroundStyle(Look.amber)
                    }
                }
                ForEach(model.warnings.filter { !$0.info }.prefix(3)) { w in
                    Label(w.message, systemImage: "exclamationmark.octagon").font(.caption).foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(model.warnings.filter { $0.info && $0.message == t("warning.series_x") }) { w in
                    Label(w.message, systemImage: "info.circle").font(.caption).foregroundStyle(Look.amber)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let err = model.catalogError { Text(err).font(.caption).foregroundStyle(.red) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct PathRow: View {
    var t: Loc
    var title: String
    @Binding var path: String
    var wine: String
    var placeholder: String
    var choose: () -> String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(title).frame(width: 100, alignment: .leading)
                TextField(placeholder, text: $path).textFieldStyle(.roundedBorder)
                Button(t("paths.choose")) { if let p = choose() { path = p } }
                Button { path = "" } label: { Image(systemName: "xmark.circle") }
                    .buttonStyle(.borderless).disabled(path.isEmpty).help(t("paths.clear")).accessibilityLabel(t("paths.clear"))
            }
            if !wine.isEmpty {
                Text("Wine: \(wine)").font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                    .padding(.leading, 108).lineLimit(1).truncationMode(.middle)
            }
        }
    }
}

struct MacHeader: View {
    var mac: MacInfo
    var t: Loc

    var body: some View {
        HStack(alignment: .center, spacing: 14) {
            Image(systemName: "laptopcomputer").font(.system(size: 34)).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 3) {
                Text(mac.model).font(Look.font(16))
                    .help("IORegistry product-name: «\(mac.modelRaw)», \(mac.identifier)")
                Text(line1).font(.callout)
                Text(line2).font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
        }
        .padding(10)
        .background(Look.steel)
    }

    private func gib(_ bytes: UInt64) -> String { t("mac.gib", t.number(Double(bytes) / 1_073_741_824, fraction: 1)) }

    private var line1: String {
        let cpu: String
        if let p = mac.performanceCores, let e = mac.efficiencyCores {
            cpu = t("mac.cpu", p + e, p, e)
        } else {
            cpu = "CPU"
        }
        let gpu = mac.gpuCores.map { t("mac.gpu", $0) } ?? t("mac.gpu.unknown")
        return [mac.chip, cpu, gpu, t("mac.memory", gib(mac.memoryBytes)), mac.macOS].joined(separator: " · ")
    }

    private var line2: String {
        t("mac.metal", mac.metalName, mac.workingSetBytes.map(gib) ?? "?")
    }
}
