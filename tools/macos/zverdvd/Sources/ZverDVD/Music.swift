import AVFoundation
import ZverCore

/// Plays the window's tune, round and round: the song in the app (music.m4a, made by music.py), or, in a build without
/// it, the short one the launcher computes (`Chiptune`). Nothing of it exists until it is first turned on, and the sound
/// device and the memory are let go when it stops: the game needs the cores, the memory and the device.
final class Music {
    /// The song's file; nil: this build has none.
    static var song: URL? { Bundle.main.url(forResource: "music", withExtension: "m4a") }

    private var engine: AVAudioEngine?
    private var player: AVAudioPlayerNode?
    private var turn: AVAudioPCMBuffer?
    private var levels = Levels()
    private var wanted = false

    var plays: Bool { engine != nil }

    func set(_ on: Bool) {
        guard on != wanted else { return }
        wanted = on
        guard on else { return stop() }
        // (Reading the song takes a moment: not on the window's thread.)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let turn = Self.song.flatMap(Self.read) ?? Self.computed()
            DispatchQueue.main.async {
                guard let self, self.wanted, self.engine == nil, let turn else { return }
                self.start(turn)
            }
        }
    }

    private static func read(_ url: URL) -> AVAudioPCMBuffer? {
        guard let file = try? AVAudioFile(forReading: url),
              let out = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)),
              (try? file.read(into: out)) != nil, out.frameLength > 0 else { return nil }
        return out
    }

    private static func computed() -> AVAudioPCMBuffer? {
        let samples = Chiptune.samples()
        guard let format = AVAudioFormat(standardFormatWithSampleRate: Chiptune.rate, channels: 1),
              let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)),
              let channel = out.floatChannelData?[0] else { return nil }
        out.frameLength = AVAudioFrameCount(samples.count)
        for (i, x) in samples.enumerated() { channel[i] = x }
        return out
    }

    private func start(_ turn: AVAudioPCMBuffer) {
        let (engine, player) = (AVAudioEngine(), AVAudioPlayerNode())
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: turn.format)
        // (No sound device: the window stays silent.)
        guard (try? engine.start()) != nil else { return }
        player.scheduleBuffer(turn, at: nil, options: .loops)
        player.play()
        (self.engine, self.player, self.turn, levels) = (engine, player, turn, Levels())
    }

    private func stop() {
        player?.stop()
        engine?.stop()
        (engine, player, turn) = (nil, nil, nil)
    }

    /// What is heard now, for the town's windows; empty: nothing.
    func bands() -> [Double] {
        guard let player, let turn, let channels = turn.floatChannelData, let now = player.lastRenderTime, now.isSampleTimeValid,
              let at = player.playerTime(forNodeTime: now) else { return [] }
        let (length, count) = (Int(turn.frameLength), Int(turn.format.channelCount))
        let start = Int(max(0, at.sampleTime)) % length
        var piece = [Float](repeating: 0, count: Levels.window)
        for i in 0..<Levels.window {
            for c in 0..<count { piece[i] += channels[c][(start + i) % length] / Float(count) }
        }
        levels.take(piece, rate: turn.format.sampleRate)
        return levels.now
    }
}
