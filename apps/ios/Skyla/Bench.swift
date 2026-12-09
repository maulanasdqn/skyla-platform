import Foundation

enum Bench {
    static func runIfRequested() {
        guard let name = ProcessInfo.processInfo.environment["SKYLA_BENCH_MODEL"] else { return }
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let path = documents.appendingPathComponent(name).path
        let context = UInt32(ProcessInfo.processInfo.environment["SKYLA_BENCH_CONTEXT"] ?? "") ?? 4096
        let prompt = String(repeating: "The quick brown fox jumps over the lazy dog near the river bank. ", count: 36)
            + "Summarize this text in one sentence."
        let engine = Engine()
        do {
            let start = Date()
            try engine.load(path: path, context: context)
            report("load \(engine.modelName) on \(engine.deviceName) in \(String(format: "%.1f", Date().timeIntervalSince(start))) s")
            _ = try engine.chat("Hello", system: "", temperature: 0, topP: 1, maxTokens: 8) { _, _ in }
            for run in 1...3 {
                engine.reset()
                let s = try engine.chat(prompt, system: "", temperature: 0, topP: 1, maxTokens: 128) { _, _ in }
                let prefill = Double(s.prompt_tokens) / (s.prefill_ms / 1000)
                report(String(format: "run %d: prompt %u tokens at %.0f tok/s, generation %u tokens at %.1f tok/s",
                              run, s.prompt_tokens, prefill, s.tokens, s.tokens_per_second))
            }
        } catch {
            report("error: \(error.localizedDescription)")
        }
        exit(0)
    }

    private static func report(_ line: String) {
        print("SKYLA_BENCH \(line)")
        fflush(stdout)
    }
}
