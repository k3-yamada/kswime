// User settings and learned corrections on disk.
//   ~/Library/Application Support/Kswime/settings.plist   (strength, direct apps…)
//   ~/Library/Application Support/Kswime/corrections.tsv  (what the user taught)
import Foundation

final class Settings {
    static let shared = Settings()

    let directory: URL
    private let settingsURL: URL
    private let correctionsURL: URL
    private let weightsURL: URL
    private let recordURL: URL
    private var dict: [String: Any]

    /// 0 aggressive, 1 balanced, 2 conservative
    var strength: Int32 {
        get { Int32(dict["strength"] as? Int ?? 1) }
        set { dict["strength"] = Int(newValue); save() }
    }

    /// Bundle identifiers that always get direct (ASCII) input.
    var directApps: [String] {
        get { dict["directApps"] as? [String] ?? ["com.apple.Terminal", "com.googlecode.iterm2", "com.microsoft.VSCode"] }
        set { dict["directApps"] = newValue; save() }
    }

    /// Offer longer words that start with the kana typed so far as candidates
    /// (prediction), right after the best one.
    var predictive: Bool {
        get { dict["predictive"] as? Bool ?? false }
        set { dict["predictive"] = newValue; save() }
    }

    /// Show the candidate window while typing (not only after Space).
    var liveCandidates: Bool {
        get { dict["liveCandidates"] as? Bool ?? false }
        set { dict["liveCandidates"] = newValue; save() }
    }

    /// Show LaTeX being typed as Unicode symbols, and commit it so with
    /// Option+Return.
    var latexSymbols: Bool {
        get { dict["latexSymbols"] as? Bool ?? true }
        set { dict["latexSymbols"] = newValue; save() }
    }

    private init() {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        directory = base.appendingPathComponent("Kswime", isDirectory: true)
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        settingsURL = directory.appendingPathComponent("settings.plist")
        correctionsURL = directory.appendingPathComponent("corrections.tsv")
        weightsURL = directory.appendingPathComponent("weights.tsv")
        recordURL = directory.appendingPathComponent("typing-log.tsv")
        if let data = try? Data(contentsOf: settingsURL),
           let d = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] {
            dict = d
        } else {
            dict = [:]
        }
    }

    private func save() {
        if let data = try? PropertyListSerialization.data(fromPropertyList: dict, format: .xml, options: 0) {
            try? data.write(to: settingsURL, options: .atomic)
        }
    }

    func loadCorrections() -> String {
        (try? String(contentsOf: correctionsURL, encoding: .utf8)) ?? ""
    }

    func saveCorrections(_ text: String) {
        try? text.write(to: correctionsURL, atomically: true, encoding: .utf8)
    }

    /// The user's own words, one `reading<TAB>surface` per line.
    var userDictionaryURL: URL { directory.appendingPathComponent("user-dictionary.tsv") }

    private static let userDictionaryTemplate = """
    # Kswime ユーザー辞書
    # 1 行に「読み」と「表記」を、タブで区切って書きます。# で始まる行は注釈です。
    # 読みはひらがな（カタカナも可）。表記は漢字でも英字でも構いません。
    # 3 列目に品詞を書けます（省略すると名詞）: 名詞、固有名詞（人名・地名。さんが続く）、サ変名詞（する が続く）
    # 保存すると、次に入力欄を選んだときから効きます。辞書の語は、同じ読みの普通の語より先に出ます。
    #
    # 例:
    # つまの\t妻野\t固有名詞
    # あざある\tAZALLY
    # てすと\t試斗\tサ変名詞

    """.replacingOccurrences(of: "\\t", with: "\t")

    func loadUserDictionary() -> String {
        (try? String(contentsOf: userDictionaryURL, encoding: .utf8)) ?? ""
    }

    /// Make sure the file exists (with a short explanation) so the menu can open it.
    func prepareUserDictionary() {
        guard !FileManager.default.fileExists(atPath: userDictionaryURL.path) else { return }
        try? Settings.userDictionaryTemplate.write(to: userDictionaryURL, atomically: true, encoding: .utf8)
    }

    /// Add one word to the file (registering a word on the spot).  The engine
    /// decides what a valid line is; false when the pair was not written.
    @discardableResult
    func addUserWord(reading: String, surface: String, using engine: Engine) -> Bool {
        prepareUserDictionary()
        let text = loadUserDictionary()
        guard let added = engine.userDictionary(text, adding: reading, surface: surface) else { return false }
        if added != text {
            do { try added.write(to: userDictionaryURL, atomically: true, encoding: .utf8) } catch { return false }
        }
        return true
    }

    /// The words the user chose, one history for the whole process (the
    /// engines share it), saved as plain text.
    var historyURL: URL { directory.appendingPathComponent("history.tsv") }

    /// The shared history is read from the file once per process; a second
    /// controller must not load an older copy over what the first has learned.
    private var historyLoaded = false

    /// Load the history into the shared memory, the first time only.
    func loadHistoryOnce(into engine: Engine) {
        guard !historyLoaded else { return }
        historyLoaded = true
        engine.importHistory((try? String(contentsOf: historyURL, encoding: .utf8)) ?? "")
    }

    func saveHistory(_ text: String) { try? text.write(to: historyURL, atomically: true, encoding: .utf8) }

    func loadWeights() -> String { (try? String(contentsOf: weightsURL, encoding: .utf8)) ?? "" }
    func saveWeights(_ text: String) { try? text.write(to: weightsURL, atomically: true, encoding: .utf8) }

    /// Record typing (before-context, typed keys, committed text) for
    /// `kswime replay`.  Off by default; local only.
    var recordTyping: Bool {
        get { dict["recordTyping"] as? Bool ?? false }
        set { dict["recordTyping"] = newValue; save() }
    }

    /// Secret mode: no learning, no token memory, no typing record
    /// (screen sharing, passwords, other people's text).
    var secretMode: Bool {
        get { dict["secretMode"] as? Bool ?? false }
        set { dict["secretMode"] = newValue; save() }
    }

    func appendRecord(before: String, typed: String, committed: String, changed: Bool, gaps: String) {
        guard recordTyping, !secretMode, !typed.isEmpty else { return }
        // the fourth column tells a line the user put right ("chosen") from
        // one accepted as first shown ("shown"), which may hold a mistake
        // nobody noticed; the fifth holds the gaps between the keystrokes in
        // milliseconds (empty when they were not all timed)
        // one record is one line: a line break in the text before the caret
        // (any document of more than one line) or in the committed text
        // would cut the record in two
        let flat = { (s: String) in s.replacingOccurrences(of: "\t", with: " ").replacingOccurrences(of: "\r\n", with: " ").replacingOccurrences(of: "\n", with: " ").replacingOccurrences(of: "\r", with: " ") }
        let line = "\(flat(before))\t\(typed)\t\(flat(committed))\t\(changed ? "chosen" : "shown")\t\(gaps)\n"
        if let h = try? FileHandle(forWritingTo: recordURL) {
            h.seekToEndOfFile(); h.write(line.data(using: .utf8)!); try? h.close()
        } else {
            try? line.write(to: recordURL, atomically: true, encoding: .utf8)
        }
    }

    /// The user changed a committed text before typing the next one: the
    /// record `committed` was followed by `observed` in the document.
    /// `kswime replay` scores the earlier line against `observed`.
    func appendEdit(committed: String, observed: String) {
        guard recordTyping, !secretMode else { return }
        let clean = { (s: String) in s.replacingOccurrences(of: "\t", with: " ").replacingOccurrences(of: "\n", with: " ") }
        let line = "#edit\t\(clean(committed))\t\(clean(observed))\n"
        if let h = try? FileHandle(forWritingTo: recordURL) {
            h.seekToEndOfFile(); h.write(line.data(using: .utf8)!); try? h.close()
        } else {
            try? line.write(to: recordURL, atomically: true, encoding: .utf8)
        }
    }

    // MARK: learning shared by the controllers

    /// What the engines have learned (corrections and weights), as last
    /// published by any of them.  Every input controller owns an engine of
    /// its own; without one shared copy, a controller that learned nothing
    /// would write its empty state over what another had just learned.
    private var sharedLearning: (corrections: String, weights: String)?
    /// Bumped whenever the shared copy changes; a controller that has seen an
    /// older value loads the copy again before it goes on.
    private(set) var learningVersion = 0

    /// The shared copy, read from the files the first time.
    func currentLearning() -> (corrections: String, weights: String) {
        if let shared = sharedLearning { return shared }
        let loaded = (corrections: loadCorrections(), weights: loadWeights())
        sharedLearning = loaded
        return loaded
    }

    /// Make what one engine has learned the shared copy and write it to the
    /// files.  False when it is what the copy already holds.
    @discardableResult
    func publishLearning(corrections: String, weights: String) -> Bool {
        let now = currentLearning()
        guard now.corrections != corrections || now.weights != weights else { return false }
        sharedLearning = (corrections, weights)
        learningVersion += 1
        saveCorrections(corrections)
        saveWeights(weights)
        return true
    }

    /// The words whose language the user corrected (F6 / F10, the toggle),
    /// with the language they were taught as.
    func learnedCorrections() -> [(token: String, japanese: Bool)] {
        currentLearning().corrections.split(separator: "\n").compactMap { line in
            let cols = line.split(separator: "\t")
            guard cols.count == 2, let bias = Int(cols[1]), bias != 0 else { return nil }
            return (String(cols[0]), bias > 0)
        }
    }

    /// Forget one of them: the shared copy and the file lose its line, and
    /// every controller loads the copy again before it goes on.  The weights
    /// the correction moved stay as they are (they hold all the learning at
    /// once and cannot give one correction back).
    func forgetCorrection(_ token: String) {
        let now = currentLearning()
        let kept = now.corrections.split(separator: "\n").filter { $0.split(separator: "\t").first.map(String.init) != token }
        let text = kept.map { $0 + "\n" }.joined()
        guard text != now.corrections else { return }
        sharedLearning = (text, now.weights)
        learningVersion += 1
        saveCorrections(text)
    }

    /// Bumped on every erase.  Each input controller owns its own engine, so
    /// a controller that sees an older value must drop its in-memory learning
    /// before it saves, or it would write the erased data back to disk.
    private(set) var learningGeneration = 0

    /// Forget everything learned (weights, token memory, typing log).
    func eraseLearning() {
        for u in [correctionsURL, weightsURL, recordURL, historyURL] { try? FileManager.default.removeItem(at: u) }
        sharedLearning = ("", "")
        learningVersion += 1
        learningGeneration += 1
    }
}
