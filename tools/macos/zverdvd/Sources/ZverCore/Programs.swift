import Foundation

/// Small programs of macOS's that answer at once (pgrep, arch).
public enum Programs {
    /// Runs one and gives its exit code and what it said; nil if it could not be started or was not done in time. For little
    /// output only. It waits without `waitUntilExit`, which turns the thread's run loop meanwhile: on the main thread the windows
    /// are then drawn again within whatever was going on.
    public static func run(_ path: String, _ arguments: [String], limit: TimeInterval = 5) -> (status: Int32, output: String)? {
        let p = Process(), pipe = Pipe(), ended = DispatchSemaphore(value: 0)
        p.executableURL = URL(fileURLWithPath: path)
        p.arguments = arguments
        p.standardOutput = pipe
        p.standardError = FileHandle.nullDevice
        p.terminationHandler = { _ in ended.signal() }
        guard (try? p.run()) != nil else { return nil }
        guard ended.wait(timeout: .now() + limit) == .success else {
            p.terminate()
            return nil
        }
        return (p.terminationStatus, String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self))
    }
}
