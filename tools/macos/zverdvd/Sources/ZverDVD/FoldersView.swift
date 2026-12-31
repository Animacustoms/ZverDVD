import ZverCore
import SwiftUI

/// "Folders": the checkout, the game and its data, what a run still lacks, and the run itself (its command, its log).
struct FoldersView: View {
    @Bindable var model: LauncherModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let t = model.t
        Within(most: model.room) { content(t) }
            .dressed()
            .environment(\.locale, model.lang.locale)
            .task {
                // (Files put in place since the app was opened.)
                if Snapshot.folder == nil { await model.lookAtGameFiles() }
                // (A game still closing is named among what a run lacks.)
                while Snapshot.folder == nil, !Task.isCancelled {
                    await model.lookForOthers()
                    try? await Task.sleep(for: .seconds(3))
                }
            }
    }

    private func content(_ t: Loc) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            // (On a low screen this scrolls, and the buttons under it stay in sight.)
            ViewThatFits(in: .vertical) {
                boxes(t)
                ScrollView { boxes(t) }
            }
            // (Two rows: in one the five are wider than the window in Russian and Ukrainian, and what is wider is cut on both sides.)
            let ready = SetupModel.offersEngine && (model.engine == nil || model.runs?.why == .engine) && !model.running
            let build = model.offersBuild && !model.running
            if ready || build {
                HStack {
                    if ready { Button(t("setup.open")) { dismiss(); model.setup.openByHand() } }
                    if build {
                        Button(t(Engine.Kind(macOS: model.macOS) == .rosetta ? "setup.build.key.x86" : ArmBuild.isReady(in: model.repo) && !model.lacksBuild ? "setup.build.key.again" : "setup.build.key")) {
                            dismiss(); model.setup.openBuild()
                        }
                    }
                }
            }
            HStack {
                Button(t("run.open_logs")) { model.openLogs() }
                Button(t("run.copy_command")) { model.copyCommand() }
                Spacer()
                Button(t("bench.close")) { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(16)
        .frame(width: 730)
    }

    private func boxes(_ t: Loc) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox(t("main.folders")) { paths(t) }
            GroupBox(t("run.title")) { run(t) }
        }
    }

    private func paths(_ t: Loc) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            PathRow(t: t, title: t("main.repo"), path: Binding(get: { model.settings.repoRoot }, set: { model.settings.repoRoot = $0; model.reloadCatalog() }),
                    wine: "", placeholder: t("main.repo.placeholder")) {
                model.choose(file: false, start: model.settings.repoRoot)
            }
            if SetupModel.source == nil, model.engine == nil {
                Text(t("setup.none_here")).font(.caption).foregroundStyle(Look.dim).fixedSize(horizontal: false, vertical: true)
            }
            PathRow(t: t, title: t("main.game"), path: $model.settings.exePath, wine: model.exeWine, placeholder: t("paths.exe.placeholder")) {
                model.choose(file: true, start: model.settings.exePath, types: ["exe"])
            }
            // The data folder (the saves), with the folder a run would really use and the saves found there, so that a
            // run does not start the game from its beginning unnoticed.
            PathRow(t: t, title: t("main.data"), path: $model.settings.dataDir,
                    wine: model.settings.dataDir.isEmpty ? "" : Wine.path(model.settings.dataDir, prefix: model.prefix),
                    placeholder: t("paths.data.placeholder")) {
                model.choose(file: false, start: model.settings.dataDir)
            }
            if let n = model.saves, n > 0 {
                Text(t("main.data.note", model.dataFolder, n)).font(.caption).foregroundStyle(Look.dim).fixedSize(horizontal: false, vertical: true)
            } else {
                Text(t("main.data.none", model.dataFolder)).font(.caption).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
            }
            // The game's own menu wins over the modes: it is said here what it changed.
            if case let chosen = model.menuChosen, !chosen.isEmpty {
                HStack(alignment: .firstTextBaseline) {
                    Text(t("main.menu.chosen", chosen.joined(separator: ", "))).font(.caption).foregroundStyle(Look.dim).fixedSize(horizontal: false, vertical: true)
                    Button(t("main.menu.reset")) { model.forgetMenu() }.disabled(model.running)
                }
            }
            // Either button chooses a folder, and with that this is no longer said.
            if let other = model.otherSaves {
                Text(t("main.data.other", other.folder, other.count)).font(.caption).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
                HStack {
                    Button(t("main.data.other.use")) { model.settings.dataDir = other.folder }
                    Button(t("main.data.other.stay")) { model.settings.dataDir = model.dataFolder }
                }
                .disabled(model.running)
            }
        }
    }

    private func run(_ t: Loc) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(model.checks) { c in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: c.ok ? "checkmark.circle.fill" : (c.warning ? "exclamationmark.triangle.fill" : "xmark.circle.fill"))
                        .foregroundStyle(c.ok ? .green : (c.warning ? Look.amber : Look.claw))
                    Text(c.name).frame(width: 190, alignment: .leading)
                    Text(c.detail).foregroundStyle(c.ok ? Look.dim : Look.text)
                        // (A warning is sentences to be read, not a path.)
                        .lineLimit(c.ok ? 1 : c.warning ? nil : 3).truncationMode(.middle).fixedSize(horizontal: false, vertical: c.warning)
                }
            }
            if let e = model.lastExit { Text(e).foregroundStyle(model.failed ? Look.claw : Look.dim) }
            if model.script != nil {
                Text(t("main.profile.note", model.mode.title, model.modeValues.count))
                    .font(.caption).foregroundStyle(Look.dim).fixedSize(horizontal: false, vertical: true)
            }
            // (Only said: the mode is never changed for anyone.)
            if model.hasEco, !model.isEco, ScriptProfile.suggestsEco(memory: model.mac.memoryBytes) {
                Text(t("main.profile.suggest", Int(model.mac.memoryBytes / 1_073_741_824)))
                    .font(.caption).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
            }
            ScrollView {
                Text(model.command).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(height: 76).padding(6).background(Look.dark)
            if !model.output.isEmpty { log }
        }
    }

    /// The run's output.
    private var log: some View {
        ScrollViewReader { proxy in
            ScrollView {
                Text(model.output.suffix(200).joined(separator: "\n"))
                    .font(.system(.caption2, design: .monospaced)).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Color.clear.frame(height: 1).id("end")
            }
            .frame(height: 110).padding(6).background(Look.dark)
            .onChange(of: model.output.count) { proxy.scrollTo("end") }
        }
    }
}
