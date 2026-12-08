// IMKInputController for Kswime.
//
// Key handling is done with the raw-event style (`handle(_:client:)`), which
// every mature macOS IME uses.  The controller owns one Rust engine per text
// client and only renders what the engine composes; no language or
// conversion logic lives here.
import Cocoa
import Carbon
import InputMethodKit

private let kVK_JIS_Eisu_: UInt16 = 102
private let kVK_JIS_Kana_: UInt16 = 104

enum Mode {
    case auto
    case direct
}

@objc(KswimeInputController)
final class KswimeInputController: IMKInputController {
    /// The engine the keys go to: the controller's own, or, while a word is
    /// being registered, the one the new word's surface is composed in.
    private var engine = Engine()
    private let panel = CandidatePanel()
    private var mode: Mode = .auto
    /// The user is editing the composition (Space on a Japanese run, or an
    /// arrow key): the judgement is final, one piece has the focus, and
    /// Space / Tab / Up / Down / digits / F6 / F7 / F10 act on that piece.
    /// Left / Right move the focus, Shift+Left / Shift+Right move its right
    /// boundary.  Typing a character leaves editing and appends.
    private var candidateMode = false
    /// Index into `lastPieces` of the focused piece while editing.
    private var focus: Int?
    private var lastPieces: [Piece] = []
    /// Which bunsetsu of the focused Japanese piece has the focus (0 for a
    /// piece with one bunsetsu).  Clamped on use: a re-render can change how
    /// many bunsetsu a piece has.
    private var segFocus = 0

    /// When each keystroke of the composition was typed (the event clock, in
    /// seconds), in buffer order.  The typing log keeps the gaps between
    /// them: romaji is typed consonant-vowel by consonant-vowel and an English
    /// word is not, and whether that rhythm tells the two apart is measured
    /// from the log (`kswime rhythm`).  Empty when it fell out of step with
    /// the buffer; the line is then logged without gaps.
    private var keyTimes: [TimeInterval] = []
    private var eventTime: TimeInterval = 0

    private func stampKeys(at index: Int, count: Int) {
        guard index == min(index, keyTimes.count), index >= 0 else { keyTimes = []; return }
        keyTimes.insert(contentsOf: Array(repeating: eventTime, count: count), at: index)
    }

    private func dropKey(at index: Int) {
        if index >= 0, index < keyTimes.count { keyTimes.remove(at: index) }
    }

    /// The gaps between the keystrokes in milliseconds ("0,112,187,…"), or ""
    /// when the times do not cover the `count` keystrokes typed.
    private func keyGaps(count: Int) -> String {
        guard count > 0, keyTimes.count == count else { return "" }
        var gaps = ["0"]
        for i in 1..<count {
            gaps.append(String(Int(max(0, min(9999, ((keyTimes[i] - keyTimes[i - 1]) * 1000).rounded())))))
        }
        return gaps.joined(separator: ",")
    }

    /// Where typing and Backspace act while the composition is still being
    /// typed (before Space): a keystroke position inside it, or nil for its
    /// end.  Left / Right move it from word to word, so a slip in the middle
    /// of a long line is put right without deleting what follows it.
    private var caret: Int?

    /// Keystroke positions the caret stops at: the ends of words and bunsetsu.
    private func caretStops() -> [Int] {
        var stops: Set<Int> = [0, engine.bufferLength]
        for p in lastPieces {
            stops.insert(p.start)
            stops.insert(p.end)
            for s in p.segments { stops.insert(s.keyEnd) }
        }
        return stops.sorted()
    }

    private func moveCaret(_ step: Int, _ client: IMKTextInput) {
        let total = engine.bufferLength
        let now = caret ?? total
        let stops = caretStops()
        guard let next = step < 0 ? stops.last(where: { $0 < now }) : stops.first(where: { $0 > now }) else { return }
        caret = next >= total ? nil : next
        render(client)
    }

    /// The focused bunsetsu of `piece`, kept inside its range.
    private func currentSeg(_ piece: Int) -> Int {
        min(segFocus, max(0, lastPieces[piece].segments.count - 1))
    }

    /// Pieces the focus can land on (words, not punctuation or spaces).
    private func focusable(_ i: Int) -> Bool { lastPieces[i].lang != .neutral }

    /// The focused piece, defaulting to the last word.
    private var focusedIndex: Int? {
        if let f = focus, f < lastPieces.count, focusable(f) { return f }
        return lastPieces.lastIndex(where: { $0.lang != .neutral })
    }

    /// Engine "run" number of a piece: pieces with candidates, counted in order.
    private func runIndex(of piece: Int) -> Int? {
        guard piece < lastPieces.count, !lastPieces[piece].candidates.isEmpty else { return nil }
        return lastPieces[..<piece].filter { !$0.candidates.isEmpty }.count
    }

    /// Where the focus lands when editing begins.  Space and Tab convert from
    /// the first Japanese word, as Japanese IMEs do; the arrow keys and the
    /// F keys start at the last word, so Left steps back from the end.
    private enum EditStart { case first, last }

    private func beginEditing(_ client: IMKTextInput, start: EditStart = .last) {
        caret = nil
        if !candidateMode {
            candidateMode = true
            render(client)   // final judgement; piece indexes may change
            switch start {
            case .first:
                focus = lastPieces.firstIndex(where: { $0.lang == .japanese }) ?? focusedIndex
                segFocus = 0
            case .last:
                // the last word, and in it the last bunsetsu
                focus = focusedIndex
                segFocus = focus.map { max(0, lastPieces[$0].segments.count - 1) } ?? 0
            }
        }
    }

    private func moveFocus(_ step: Int, _ client: IMKTextInput) {
        beginEditing(client)
        guard var i = focusedIndex else { return }
        // inside a piece with several bunsetsu, the arrow walks them first
        let next = currentSeg(i) + step
        if next >= 0 && next < lastPieces[i].segments.count {
            segFocus = next
            render(client)
            return
        }
        var j = i + step
        while j >= 0 && j < lastPieces.count {
            if focusable(j) {
                i = j
                segFocus = step > 0 ? 0 : max(0, lastPieces[j].segments.count - 1)
                break
            }
            j += step
        }
        focus = i
        render(client)
    }

    /// A Japanese piece with several bunsetsu offers each bunsetsu's own
    /// candidates; a piece with one keeps the whole-run list (which also has
    /// the kana, katakana and width forms).
    private func hasBunsetsuCandidates(_ piece: Int) -> Bool {
        lastPieces[piece].lang == .japanese && lastPieces[piece].segments.count > 1
    }

    private func cycleCandidate(_ step: Int, _ client: IMKTextInput, start: EditStart = .last) {
        beginEditing(client, start: start)
        guard let i = focusedIndex, let run = runIndex(of: i) else { render(client); return }
        if hasBunsetsuCandidates(i) {
            // several bunsetsu: step only the focused one, not the whole run
            engine.nextSegmentCandidate(run: run, seg: currentSeg(i), step: step)
        } else {
            engine.nextCandidate(run: run, step: step)
        }
        render(client)
    }

    /// Move the right boundary of the focused piece by one keystroke: +1
    /// takes the next keystroke into this piece's language, -1 gives the
    /// last keystroke to the following word's language (or the other
    /// language).  Boundaries inside one Japanese run are the converter's;
    /// this moves language boundaries.  Nothing is learned per key press: the
    /// engine learns the final boundary once, on commit or when typing goes on.
    private func moveBoundary(_ delta: Int, _ client: IMKTextInput) {
        beginEditing(client)
        guard let i = focusedIndex else { return }
        let p = lastPieces[i]
        // the right end of a bunsetsu that is not the piece's last is a
        // bunsetsu boundary, not a language boundary
        if p.lang == .japanese, currentSeg(i) < p.segments.count - 1 {
            moveBunsetsu(forward: delta > 0, client)
            return
        }
        let total = engine.bufferLength
        if delta > 0 {
            guard p.end < total else { return }
            engine.nudgeLanguage(start: p.start, end: p.end + 1, lang: p.lang)
        } else {
            guard p.end - p.start > 1 else { return }
            let next = lastPieces[(i + 1)...].first(where: { $0.lang != .neutral })?.lang
            let other: PieceLang = next ?? (p.lang == .japanese ? .english : .japanese)
            engine.nudgeLanguage(start: p.end - 1, end: p.end, lang: other)
        }
        render(client)
        focus = lastPieces.firstIndex(where: { $0.start <= p.start && p.start < $0.end && $0.lang != .neutral }) ?? focusedIndex
        render(client)
    }

    /// Move the right end of the focused bunsetsu by one kana: the bunsetsu
    /// boundary there moves, or, on the last bunsetsu, a boundary appears one
    /// kana before the piece's end.  The converter re-converts around it.
    /// (Option+Shift+Left/Right; Shift+Left/Right do this too, except on the
    /// last bunsetsu, where they move the language boundary.)
    private func moveBunsetsu(forward: Bool, _ client: IMKTextInput) {
        beginEditing(client)
        guard let i = focusedIndex, lastPieces[i].lang == .japanese else { return }
        let segs = lastPieces[i].segments
        guard !segs.isEmpty, let moved = engine.stepCut(at: segs[currentSeg(i)].keyEnd, forward: forward) else { return }
        render(client)
        if let i2 = focusedIndex, let k = lastPieces[i2].segments.firstIndex(where: { $0.keyEnd == moved }) {
            segFocus = k
        }
        render(client)
    }

    // MARK: - Registering a word on the spot (F5)

    /// A word is being registered: `reading` is the focused word's (or
    /// bunsetsu's) kana, and the user now types its surface the usual way, in
    /// an engine of its own.  `outer` keeps the composition the word came
    /// from; Return writes the word to the user dictionary and goes back to
    /// it, so the line that was being typed is converted with the new word.
    private struct Registration {
        let outer: Engine
        var reading: String
    }
    private var registration: Registration?

    /// Something is on screen as marked text.
    private var composing: Bool { registration != nil || !engine.isEmpty }

    private func beginRegistration(_ client: IMKTextInput) {
        guard registration == nil, !engine.isEmpty else { return }
        beginEditing(client)
        guard let i = focusedIndex, lastPieces[i].lang == .japanese else { return }
        let p = lastPieces[i]
        let reading = p.segments.count > 1 ? engine.segmentKana(piece: i, seg: currentSeg(i)) : p.kana
        guard !reading.isEmpty else { return }
        let inner = Engine()
        inner.setStrength(Settings.shared.strength)
        inner.setUserDictionary(Settings.shared.loadUserDictionary())
        // choosing the kanji of a new word is not how the user writes prose
        inner.setLearningPaused(true)
        registration = Registration(outer: engine, reading: reading)
        engine = inner
        keyTimes = []
        caret = nil
        candidateMode = false
        focus = nil
        segFocus = 0
        render(client)
    }

    /// Back to the composition the word came from.  With a `surface`, the
    /// word goes to the user dictionary first.
    private func endRegistration(surface: String?) {
        guard let reg = registration else { return }
        registration = nil
        engine = reg.outer
        keyTimes = []
        caret = nil
        candidateMode = false
        focus = nil
        segFocus = 0
        if let surface = surface {
            Settings.shared.addUserWord(reading: reg.reading, surface: surface, using: engine)
            engine.setUserDictionary(Settings.shared.loadUserDictionary())
        }
    }

    /// Backspace before any surface is typed shortens the reading from its
    /// end (つまのさんが → つまの); nothing left cancels.
    private func trimRegistrationReading(_ client: IMKTextInput) {
        guard var reg = registration else { return }
        reg.reading.removeLast()
        if reg.reading.isEmpty {
            endRegistration(surface: nil)
        } else {
            registration = reg
        }
        render(client)
    }

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        super.init(server: server, delegate: delegate, client: inputClient)
        engine.setStrength(Settings.shared.strength)
        let learned = Settings.shared.currentLearning()
        engine.importCorrections(learned.corrections)
        engine.importWeights(learned.weights)
        seenLearningVersion = Settings.shared.learningVersion
        engine.setUserDictionary(Settings.shared.loadUserDictionary())
        applyPrediction()
        Settings.shared.loadHistoryOnce(into: engine)
        engine.setLearningPaused(Settings.shared.secretMode)
    }

    /// Commits since the history was last written; an IME can be ended without
    /// a deactivate, so it is also saved every so often.
    private static var commitsSinceHistorySave = 0
    private static let commitsPerHistorySave = 50

    /// Write the shared history to its file (not while secret mode is on:
    /// nothing was learned, and the file stays as it was).
    private func saveHistory() {
        guard !Settings.shared.secretMode else { return }
        KswimeInputController.commitsSinceHistorySave = 0
        Settings.shared.saveHistory(engine.historyTSV)
    }

    /// How many predicted words to offer (0 = prediction off).
    private static let predictionCount = 5.0

    private func applyPrediction() {
        engine.setParam("predict", Settings.shared.predictive ? KswimeInputController.predictionCount : 0)
    }

    /// Generation of the learned data this controller's engine was loaded from.
    private var seenLearningGeneration = Settings.shared.learningGeneration

    /// Version of the shared learning this controller's engine holds.
    private var seenLearningVersion = 0

    /// Hand what this engine has learned to the other controllers and the
    /// files (after a commit, an undo, and when the controller is left).
    private func publishLearning() {
        // nothing is learned in secret mode or while registering a word, and
        // an engine that has not caught up with the others must not write
        // its older state over theirs
        guard !Settings.shared.secretMode, registration == nil,
              seenLearningVersion == Settings.shared.learningVersion,
              seenLearningGeneration == Settings.shared.learningGeneration else { return }
        if Settings.shared.publishLearning(corrections: engine.corrections, weights: engine.weightsTSV) {
            seenLearningVersion = Settings.shared.learningVersion
        }
    }

    /// Settings are process-wide but every controller has its own engine, so
    /// a menu action taken in one controller must be re-applied to the others
    /// before they learn or save: drop learning that was erased elsewhere,
    /// and follow secret mode.
    private func syncSharedLearningState() {
        // the engine in use while registering is not the one that learns
        guard registration == nil else { return }
        if seenLearningGeneration != Settings.shared.learningGeneration {
            engine.resetLearning()
            seenLearningGeneration = Settings.shared.learningGeneration
        }
        // another controller learned something: take it over, between
        // compositions (the one being typed keeps what it was judged with)
        if seenLearningVersion != Settings.shared.learningVersion, engine.isEmpty {
            let learned = Settings.shared.currentLearning()
            engine.resetLearning()
            engine.importCorrections(learned.corrections)
            engine.importWeights(learned.weights)
            seenLearningVersion = Settings.shared.learningVersion
        }
        engine.setLearningPaused(Settings.shared.secretMode)
    }

    /// 20 characters before the caret and the committed text, for the
    /// local typing log (off unless the user enables it in the menu).
    private var lastBefore = ""

    /// The last commit, until the next composition starts: what was inserted
    /// and where the caret stood right after.  When the next composition
    /// begins, the text now standing in that place is compared with it; a
    /// difference is the user's post-commit edit (retyping instead of F6/F10)
    /// and goes to the typing log as `#edit`, so the replay measures the
    /// corrections the engine never saw.
    private struct LastCommit { let text: String; let caretAfter: Int }
    private var lastCommit: LastCommit?

    private func noteCommit(_ text: String, _ client: IMKTextInput) {
        guard Settings.shared.recordTyping, !Settings.shared.secretMode, !text.isEmpty else { lastCommit = nil; return }
        let sel = client.selectedRange()
        guard sel.location != NSNotFound else { lastCommit = nil; return }
        lastCommit = LastCommit(text: text, caretAfter: sel.location)
    }

    /// Called when a new composition starts with nothing marked.
    private func detectPostCommitEdit(_ client: IMKTextInput) {
        guard let lc = lastCommit else { return }
        lastCommit = nil
        let sel = client.selectedRange()
        guard sel.location != NSNotFound, sel.length == 0 else { return }
        let len = lc.text.utf16.count
        let start = lc.caretAfter - len
        // The caret must still be near the end of the committed text: a move
        // elsewhere (or a long direct-mode run) makes the comparison meaningless.
        let delta = sel.location - lc.caretAfter
        guard start >= 0, sel.location >= start, delta >= -len, delta <= len + 10 else { return }
        guard let observed = client.attributedSubstring(from: NSRange(location: start, length: sel.location - start))?.string else { return }
        if observed != lc.text {
            Settings.shared.appendEdit(committed: lc.text, observed: observed)
        }
    }

    // MARK: - IMK lifecycle

    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
    }

    override func activateServer(_ sender: Any!) {
        // Never query the client's text here (Chromium can deadlock); only
        // the bundle identifier is safe.
        if let bundle = client()?.bundleIdentifier(), Settings.shared.directApps.contains(bundle) {
            mode = .direct
        }
        engine.setStrength(Settings.shared.strength)
        // pick up edits of the user dictionary without restarting the IME
        engine.setUserDictionary(Settings.shared.loadUserDictionary())
        applyPrediction()
        syncSharedLearningState()
    }

    override func deactivateServer(_ sender: Any!) {
        endRegistration(surface: nil)
        syncSharedLearningState()
        commitIfNeeded()
        saveHistory()
        panel.hide()
        publishLearning()
    }

    override func commitComposition(_ sender: Any!) {
        commitIfNeeded()
    }

    /// Mode changed from the input menu or the system shortcut.
    override func setValue(_ value: Any!, forTag tag: Int, client sender: Any!) {
        guard let id = value as? String else { return }
        if id.hasSuffix(".direct") {
            commitIfNeeded()
            mode = .direct
        } else if id.hasSuffix(".auto") {
            mode = .auto
        }
    }

    override func menu() -> NSMenu! {
        let m = NSMenu(title: "Kswime")
        func item(_ title: String, _ sel: Selector, checked: Bool = false, tag: Int = 0) -> NSMenuItem {
            let i = NSMenuItem(title: title, action: sel, keyEquivalent: "")
            i.target = self
            i.state = checked ? .on : .off
            i.tag = tag
            return i
        }
        m.addItem(item("選択中の語の日本語／英語を反転して学習 (F6/F10)", #selector(menuToggleLanguage)))
        m.addItem(NSMenuItem.separator())
        let s = Settings.shared.strength
        m.addItem(item("判定: 英語寄り", #selector(menuStrength(_:)), checked: s == 0, tag: 0))
        m.addItem(item("判定: 標準", #selector(menuStrength(_:)), checked: s == 1, tag: 1))
        m.addItem(item("判定: 日本語寄り", #selector(menuStrength(_:)), checked: s == 2, tag: 2))
        m.addItem(NSMenuItem.separator())
        m.addItem(item("候補を入力中も表示", #selector(menuLiveCandidates), checked: Settings.shared.liveCandidates))
        m.addItem(item("LaTeX を記号で表示", #selector(menuLatexSymbols), checked: Settings.shared.latexSymbols))
        m.addItem(item("推測変換（長い語を候補に足す）", #selector(menuPredictive), checked: Settings.shared.predictive))
        m.addItem(item("なぜこの判定か (Ctrl+E 相当)", #selector(menuExplain)))
        m.addItem(NSMenuItem.separator())
        m.addItem(item("シークレットモード（学習・記録を一時停止）", #selector(menuSecret), checked: Settings.shared.secretMode))
        m.addItem(item("打鍵を記録する（ローカル、replay 用）", #selector(menuRecord), checked: Settings.shared.recordTyping))
        // what F6 / F10 taught, one item a word: choosing one forgets it (a
        // key pressed by mistake must be easy to take back later)
        let learned = Settings.shared.learnedCorrections()
        let forget = NSMenuItem(title: "覚えた日本語／英語の直し（\(learned.count) 語）", action: nil, keyEquivalent: "")
        let list = NSMenu(title: forget.title)
        if learned.isEmpty {
            list.addItem(NSMenuItem(title: "まだありません", action: nil, keyEquivalent: ""))
        } else {
            list.addItem(NSMenuItem(title: "選んだ語の直しを忘れる", action: nil, keyEquivalent: ""))
            list.addItem(NSMenuItem.separator())
            for c in learned {
                let i = item("\(c.token) → \(c.japanese ? "日本語" : "英語")", #selector(menuForgetCorrection(_:)))
                i.representedObject = c.token
                list.addItem(i)
            }
        }
        forget.submenu = list
        m.addItem(forget)
        m.addItem(item("学習をすべて消去", #selector(menuErase)))
        if let bundle = client()?.bundleIdentifier() {
            let direct = Settings.shared.directApps.contains(bundle)
            m.addItem(item("このアプリでは常に英数 (\(bundle))", #selector(menuDirectApp), checked: direct))
        }
        m.addItem(NSMenuItem.separator())
        m.addItem(item("選択中の読みを単語登録 (F5)", #selector(menuRegisterWord)))
        m.addItem(item("ユーザー辞書を開く（読み⇥表記）", #selector(menuOpenUserDictionary)))
        m.addItem(item("設定フォルダを開く", #selector(menuOpenFolder)))
        m.addItem(item("Kswime エンジン \(Engine.version)", #selector(menuNoop)))
        return m
    }

    @objc private func menuToggleLanguage() { toggleLastLanguage() }
    @objc private func menuStrength(_ sender: NSMenuItem) {
        Settings.shared.strength = Int32(sender.tag)
        engine.setStrength(Settings.shared.strength)
    }
    @objc private func menuLiveCandidates() { Settings.shared.liveCandidates.toggle() }
    @objc private func menuLatexSymbols() { Settings.shared.latexSymbols.toggle() }
    @objc private func menuPredictive() {
        Settings.shared.predictive.toggle()
        applyPrediction()
    }
    @objc private func menuDirectApp() {
        guard let bundle = client()?.bundleIdentifier() else { return }
        var apps = Settings.shared.directApps
        if let i = apps.firstIndex(of: bundle) { apps.remove(at: i); mode = .auto } else { apps.append(bundle); commitIfNeeded(); mode = .direct }
        Settings.shared.directApps = apps
    }
    @objc private func menuRegisterWord() {
        guard let client = client() else { return }
        beginRegistration(client)
    }
    @objc private func menuOpenFolder() { NSWorkspace.shared.open(Settings.shared.directory) }
    @objc private func menuOpenUserDictionary() {
        Settings.shared.prepareUserDictionary()
        let url = Settings.shared.userDictionaryURL
        // a .tsv would open in a spreadsheet by default; a text editor keeps the tabs
        if let editor = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.TextEdit") {
            NSWorkspace.shared.open([url], withApplicationAt: editor, configuration: NSWorkspace.OpenConfiguration())
        } else {
            NSWorkspace.shared.open(url)
        }
    }
    @objc private func menuRecord() { Settings.shared.recordTyping.toggle() }
    @objc private func menuSecret() {
        Settings.shared.secretMode.toggle()
        engine.setLearningPaused(Settings.shared.secretMode)
    }
    @objc private func menuForgetCorrection(_ sender: NSMenuItem) {
        guard let token = sender.representedObject as? String else { return }
        // what is being typed is committed first: this engine's learning is
        // published, and it is free to load the shared copy again
        commitIfNeeded()
        publishLearning()
        Settings.shared.forgetCorrection(token)
        syncSharedLearningState()
    }
    @objc private func menuErase() {
        Settings.shared.eraseLearning()
        // the history is shared by every engine, so it is erased here, once;
        // the controllers that notice the erase later reset only their own learning
        engine.clearHistory()
        syncSharedLearningState()
    }
    @objc private func menuExplain() {
        let text = engine.explanation
        guard !text.isEmpty else { return }
        let alert = NSAlert()
        alert.messageText = "判定の理由"
        alert.informativeText = text
        alert.runModal()
    }
    @objc private func menuNoop() {}

    // MARK: - Key handling

    /// The key before this one committed a composition.  A Backspace or an
    /// undo (Cmd+Z) now means the user does not stand by what was committed,
    /// so the engine takes back what that composition taught it.
    private var justCommitted = false

    /// Esc was pressed once on a long composition: the next Esc clears it,
    /// any other key carries on.  One slip of the finger must not cost a
    /// whole sentence.
    private var escArmed = false
    /// Compositions up to this many keystrokes are cleared by one Esc (they
    /// are quick to type again).
    private static let escClearsAtOnce = 12

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event, event.type == .keyDown, let client = sender as? IMKTextInput else { return false }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let keyCode = event.keyCode
        eventTime = event.timestamp
        syncSharedLearningState()
        let afterCommit = justCommitted
        justCommitted = false
        let escWasArmed = escArmed
        escArmed = false

        // JIS keys switch modes in every state.
        if keyCode == kVK_JIS_Eisu_ {
            commitIfNeeded()
            mode = .direct
            return true
        }
        if keyCode == kVK_JIS_Kana_ {
            mode = .auto
            return true
        }
        if mode == .direct {
            return false
        }

        // Command / Control shortcuts belong to the application.
        if flags.contains(.command) || flags.contains(.control) {
            if composing {
                commitIfNeeded()
            } else if afterCommit, flags.contains(.command), event.charactersIgnoringModifiers?.lowercased() == "z" {
                engine.undoLearning()
                publishLearning()
            }
            return false
        }

        // Registering a word, before any of its surface is typed: the reading
        // can be shortened or the registration cancelled; nothing else of the
        // editing keys has anything to act on, and none may reach the application.
        if registration != nil, engine.isEmpty {
            switch Int(keyCode) {
            case kVK_Escape:
                endRegistration(surface: nil)
                render(client)
                return true
            case kVK_Delete:
                trimRegistrationReading(client)
                return true
            case kVK_Return, kVK_ANSI_KeypadEnter, kVK_Tab, kVK_LeftArrow, kVK_RightArrow, kVK_UpArrow, kVK_DownArrow,
                 kVK_Home, kVK_End, kVK_PageUp, kVK_PageDown, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10:
                return true
            default:
                break
            }
        }

        switch Int(keyCode) {
        case kVK_Return, kVK_ANSI_KeypadEnter:
            guard !engine.isEmpty else { return false }
            if registration != nil {
                // the surface is what the inner composition shows
                let surface = engine.commit().trimmingCharacters(in: .whitespaces)
                endRegistration(surface: surface.isEmpty ? nil : surface)
                render(client)
                return true
            }
            // Option+Return commits LaTeX as the symbols the hint shows
            commitIfNeeded(asSymbols: flags.contains(.option) && Settings.shared.latexSymbols)
            return true
        case kVK_Escape:
            guard !engine.isEmpty else { return false }
            if candidateMode {
                // first Esc: back to the converter's own choices, out of editing
                revertCandidates()
                candidateMode = false
                focus = nil
                render(client)
                return true
            }
            if caret != nil {
                // first Esc: the caret goes back to the end of the line
                caret = nil
                render(client)
                return true
            }
            // a long composition asks once more before it goes
            if engine.bufferLength > Self.escClearsAtOnce, !escWasArmed {
                escArmed = true
                render(client)
                return true
            }
            // giving the composition up also takes back what it taught (F6 / F10,
            // a moved boundary): only what the user commits is a lesson
            engine.undoLearning()
            engine.clear()
            keyTimes = []
            caret = nil
            candidateMode = false
            focus = nil
            render(client)
            return true
        case kVK_Delete:
            guard !engine.isEmpty else {
                // deleting what was just committed: that commit teaches nothing
                if afterCommit {
                    engine.undoLearning()
                    publishLearning()
                }
                return false
            }
            if candidateMode {
                candidateMode = false
                focus = nil
            } else if let at = caret {
                // the keystroke before the caret; at the front there is none
                if at > 0 {
                    engine.splice((at - 1)..<at, with: "")
                    dropKey(at: at - 1)
                    caret = engine.isEmpty ? nil : at - 1
                }
            } else {
                if engine.backspace(), !keyTimes.isEmpty { keyTimes.removeLast() }
            }
            render(client)
            return true
        case kVK_ForwardDelete where caret != nil && !candidateMode:
            if let at = caret {
                engine.splice(at..<(at + 1), with: "")
                dropKey(at: at)
                if at >= engine.bufferLength { caret = nil }
            }
            render(client)
            return true
        case kVK_Tab:
            // Tab never commits: it opens the candidates like Space, even while
            // the tail is undecided, and goes on to the next one
            guard !engine.isEmpty else { return false }
            cycleCandidate(flags.contains(.shift) ? -1 : 1, client, start: .first)
            return true
        case kVK_DownArrow where !engine.isEmpty:
            cycleCandidate(1, client)
            return true
        case kVK_UpArrow where !engine.isEmpty:
            cycleCandidate(-1, client)
            return true
        case kVK_LeftArrow where !engine.isEmpty:
            if flags.contains(.shift) && flags.contains(.option) {
                moveBunsetsu(forward: false, client)
            } else if flags.contains(.shift) {
                moveBoundary(-1, client)
            } else if candidateMode {
                moveFocus(-1, client)
            } else {
                // still typing: the arrows move the caret, as in any text
                moveCaret(-1, client)
            }
            return true
        case kVK_RightArrow where !engine.isEmpty:
            if flags.contains(.shift) && flags.contains(.option) {
                moveBunsetsu(forward: true, client)
            } else if flags.contains(.shift) {
                moveBoundary(1, client)
            } else if candidateMode {
                moveFocus(1, client)
            } else {
                moveCaret(1, client)
            }
            return true
        case kVK_Home where !engine.isEmpty && !candidateMode:
            caret = 0
            render(client)
            return true
        case kVK_End where !engine.isEmpty && !candidateMode:
            caret = nil
            render(client)
            return true
        case kVK_Home where !engine.isEmpty:
            beginEditing(client)
            focus = lastPieces.firstIndex(where: { $0.lang != .neutral })
            segFocus = 0
            render(client)
            return true
        case kVK_End where !engine.isEmpty:
            beginEditing(client)
            focus = lastPieces.lastIndex(where: { $0.lang != .neutral })
            segFocus = focus.map { max(0, lastPieces[$0].segments.count - 1) } ?? 0
            render(client)
            return true
        case kVK_F5:
            // register the focused word; while registering there is no word in a word
            guard !engine.isEmpty else { return false }
            if registration == nil { beginRegistration(client) }
            return true
        case kVK_F6:
            return selectHiragana(client)
        case kVK_F7:
            return selectKatakana(client)
        case kVK_F8:
            return selectForm(.halfKatakana, client)
        case kVK_F9:
            return selectForm(.fullRoman, client)
        case kVK_F10:
            return forceFocusedLanguage(.english, client)
        case kVK_LeftArrow, kVK_RightArrow, kVK_UpArrow, kVK_DownArrow, kVK_Home, kVK_End, kVK_PageUp, kVK_PageDown:
            return false
        default:
            break
        }

        guard let chars = event.characters, chars.count == 1, let scalar = chars.unicodeScalars.first else {
            if composing { commitIfNeeded() }
            return false
        }
        // Dead keys, control characters and non-ASCII (Option-key symbols) go
        // straight to the application.
        guard scalar.value >= 0x20, scalar.value < 0x7f else {
            if composing { commitIfNeeded() }
            return false
        }

        if candidateMode {
            if chars == " " {
                cycleCandidate(flags.contains(.shift) ? -1 : 1, client)
                return true
            }
            if let d = Int(chars), (1...9).contains(d), let i = focusedIndex, let run = runIndex(of: i) {
                if hasBunsetsuCandidates(i), !lastPieces[i].segCandidates.isEmpty {
                    let selected = lastPieces[i].segSelected
                    engine.selectSegmentCandidate(run: run, seg: currentSeg(i), index: (selected / 9) * 9 + d - 1)
                } else {
                    let selected = lastPieces[i].selected
                    engine.selectCandidate(run: run, index: (selected / 9) * 9 + d - 1)
                }
                render(client)
                return true
            }
            // any other key: accept the candidates and continue typing
            candidateMode = false
            focus = nil
        }

        if chars == " ", !engine.isEmpty, !flags.contains(.shift) {
            // Space on a Japanese run opens the candidate window instead of
            // inserting a space (the Japanese convention).  Decide on the
            // *final* judgement: while typing, a short tail is still undecided
            // ("tugi") or leaning English ("cpu,memori"), and the space would
            // otherwise be inserted literally (次 の, メモリ の).  Shift+Space
            // always inserts a space.
            let decided = engine.compose(final: true)
            if decided.last(where: { $0.lang != .neutral })?.lang == .japanese {
                beginEditing(client, start: .first)
                return true
            }
        }

        if engine.isEmpty, registration != nil {
            // a word's surface stands alone: no text around it
            engine.resetContext()
        } else if engine.isEmpty {
            detectPostCommitEdit(client)
            let (before, after) = surroundingText(client)
            lastBefore = before
            engine.setContext(before: before)
            engine.setContext(after: after)
        }
        if let at = caret {
            engine.splice(at..<at, with: chars)
            stampKeys(at: at, count: chars.count)
            caret = at + 1
        } else {
            // an empty buffer starts the times afresh
            if engine.isEmpty { keyTimes = [] }
            let had = engine.bufferLength
            engine.push(chars)
            stampKeys(at: had, count: engine.bufferLength - had)
        }
        render(client)
        return true
    }

    // MARK: - Rendering

    private func render(_ client: IMKTextInput) {
        if let at = caret, at >= engine.bufferLength { caret = nil }
        // the engine fills a piece's bunsetsu candidates for the bunsetsu in focus
        if candidateMode, let i = focusedIndex, let run = runIndex(of: i), hasBunsetsuCandidates(i) {
            engine.setSegmentFocus(run: run, seg: currentSeg(i))
        }
        let pieces = engine.compose(final: candidateMode)
        lastPieces = pieces
        let text = NSMutableAttributedString()
        if let reg = registration {
            // what is being registered stands before the surface being typed
            var attrs = mark(forStyle: kTSMHiliteRawText, at: NSRange(location: 0, length: 0)) as? [NSAttributedString.Key: Any] ?? [:]
            attrs[.foregroundColor] = NSColor.secondaryLabelColor
            text.append(NSAttributedString(string: "［登録 \(reg.reading)］", attributes: attrs))
        }
        if pieces.isEmpty {
            client.setMarkedText(text, selectionRange: NSRange(location: text.length, length: 0), replacementRange: notFound)
            panel.hide()
            return
        }
        let focused: Int? = candidateMode ? focusedIndex : nil
        let shown = focused ?? pieces.lastIndex(where: { $0.candidates.count > 1 })
        var focusedRange: NSRange?
        // where the caret stands in the text shown: at the nearest end of a
        // word or bunsetsu at or before it (inside a word being retyped the
        // text has no place of its own for it)
        var caretOffset: Int?
        for (i, p) in pieces.enumerated() {
            // confidence drives the underline: confident = thin, tentative or
            // undecided = raw (dotted) so the eye lands on what may be wrong;
            // the focused piece is drawn as the selected segment
            let style: Int
            switch p.lang {
            case .japanese, .english: style = p.confidence == 0 ? kTSMHiliteConvertedText : kTSMHiliteRawText
            case .neutral: style = p.pending ? kTSMHiliteRawText : kTSMHiliteConvertedText
            }
            var attrs = mark(forStyle: style, at: NSRange(location: text.length, length: p.text.utf16.count)) as? [NSAttributedString.Key: Any] ?? [:]
            if p.confidence == 2 { attrs[.foregroundColor] = NSColor.secondaryLabelColor }
            let pieceStart = text.length
            text.append(NSAttributedString(string: p.text, attributes: attrs))
            if let at = caret, !candidateMode, p.start <= at {
                caretOffset = pieceStart
                for s in p.segments where s.keyEnd <= at { caretOffset = pieceStart + s.utf16End }
                if p.end <= at { caretOffset = text.length }
            }
            if i == focused {
                // Only the focused part is drawn selected: the whole piece, or,
                // in a piece of several bunsetsu, the focused bunsetsu.
                var range = NSRange(location: pieceStart, length: p.text.utf16.count)
                if p.segments.count > 1 {
                    let k = currentSeg(i)
                    let from = k == 0 ? 0 : p.segments[k - 1].utf16End
                    range = NSRange(location: pieceStart + from, length: p.segments[k].utf16End - from)
                }
                // Hosts draw the selected range (not the attributes) as the
                // highlighted segment, so the selection follows the focus.
                focusedRange = range
                // kTSMHiliteSelectedConvertedText alone is hard to tell from the
                // other underlines in many hosts, so say it explicitly.
                var selected = mark(forStyle: kTSMHiliteSelectedConvertedText, at: range) as? [NSAttributedString.Key: Any] ?? [:]
                selected[.underlineStyle] = NSUnderlineStyle.thick.rawValue
                selected[.underlineColor] = NSColor.controlAccentColor
                selected[.markedClauseSegment] = i
                text.addAttributes(selected, range: range)
            }
        }
        let selection = focusedRange ?? NSRange(location: caretOffset ?? text.length, length: 0)
        client.setMarkedText(text, selectionRange: selection, replacementRange: notFound)

        // LaTeX in what is shown, as symbols: a hint under the composition
        let symbols = Settings.shared.latexSymbols ? engine.latexUnicode(pieces.map(\.text).joined()) : nil
        let symbolHint = symbols.map { "\($0)　⌥Return で記号として確定" }
        if escArmed {
            var rect = NSRect.zero
            client.attributes(forCharacterIndex: 0, lineHeightRectangle: &rect)
            panel.show(candidates: [], selected: 0, caret: rect, level: NSWindow.Level(rawValue: Int(client.windowLevel()) + 1),
                       title: "もう一度 Esc で入力をすべて消去（ほかのキーで続行）")
        } else if let idx = shown, candidateMode || Settings.shared.liveCandidates, pieces[idx].candidates.count > 1 {
            var rect = NSRect.zero
            client.attributes(forCharacterIndex: 0, lineHeightRectangle: &rect)
            var title: String?
            if candidateMode {
                let words = pieces.indices.filter { pieces[$0].lang != .neutral }
                if let n = words.firstIndex(of: idx) {
                    let p = pieces[idx]
                    title = "\(n + 1)/\(words.count)  \(p.lang == .japanese ? p.kana : p.text)"
                    if p.segments.count > 1 {
                        // name the bunsetsu too: some hosts draw no highlight
                        let k = currentSeg(idx)
                        let from = k == 0 ? 0 : p.segments[k - 1].utf16End
                        let part = (p.text as NSString).substring(with: NSRange(location: from, length: p.segments[k].utf16End - from))
                        title = "\(n + 1)/\(words.count)  文節 \(k + 1)/\(p.segments.count)  \(part)"
                    }
                }
            }
            // in candidate mode a piece of several bunsetsu lists the focused bunsetsu's own candidates
            let bunsetsuList = candidateMode && !pieces[idx].segCandidates.isEmpty
            panel.show(candidates: bunsetsuList ? pieces[idx].segCandidates : pieces[idx].candidates,
                       selected: bunsetsuList ? pieces[idx].segSelected : pieces[idx].selected, caret: rect,
                       level: NSWindow.Level(rawValue: Int(client.windowLevel()) + 1), title: title ?? symbolHint)
        } else if let hint = symbolHint {
            var rect = NSRect.zero
            client.attributes(forCharacterIndex: 0, lineHeightRectangle: &rect)
            panel.show(candidates: [], selected: 0, caret: rect, level: NSWindow.Level(rawValue: Int(client.windowLevel()) + 1), title: hint)
        } else {
            panel.hide()
        }
    }

    private var notFound: NSRange { NSRange(location: NSNotFound, length: 0) }

    /// Commit the composition.  `asSymbols` inserts its LaTeX as Unicode
    /// symbols; the typing log keeps the LaTeX, which is what was typed for.
    private func commitIfNeeded(asSymbols: Bool = false) {
        // Anything that commits other than Return (a shortcut, a mode key,
        // losing the focus) gives up a registration and commits the line it
        // came from.
        endRegistration(surface: nil)
        guard !engine.isEmpty, let client = client() else { return }
        let typed = engine.buffer
        let changed = engine.userChanged
        let gaps = keyGaps(count: engine.bufferLength)
        keyTimes = []
        let text = engine.commit()
        Settings.shared.appendRecord(before: lastBefore, typed: typed, committed: text, changed: changed, gaps: gaps)
        caret = nil
        candidateMode = false
        focus = nil
        lastPieces = []
        client.setMarkedText(NSAttributedString(string: ""), selectionRange: NSRange(location: 0, length: 0), replacementRange: notFound)
        let inserted = asSymbols ? engine.latexUnicode(text) ?? text : text
        client.insertText(inserted, replacementRange: notFound)
        panel.hide()
        noteCommit(inserted, client)
        publishLearning()
        justCommitted = true
        KswimeInputController.commitsSinceHistorySave += 1
        if KswimeInputController.commitsSinceHistorySave >= KswimeInputController.commitsPerHistorySave { saveHistory() }
    }

    private func toggleLastLanguage() {
        guard !engine.isEmpty, let client = client() else { return }
        if let i = focusedIndex {
            let p = lastPieces[i]
            _ = forceFocusedLanguage(p.lang == .japanese ? .english : .japanese, client)
        } else {
            _ = engine.toggleLastLanguage()
            render(client)
        }
    }

    /// F6 / F10: the focused word (the last word unless the user moved the
    /// focus) becomes Japanese / English for this composition, and the
    /// engine learns from it.  Editing continues on the same word.
    private func forceFocusedLanguage(_ lang: PieceLang, _ client: IMKTextInput) -> Bool {
        guard !engine.isEmpty else { return false }
        beginEditing(client)
        guard let i = focusedIndex else { return false }
        let p = lastPieces[i]
        if p.lang != lang {
            engine.forceLanguage(start: p.start, end: p.end, lang: lang)
        }
        render(client)
        focus = lastPieces.firstIndex(where: { $0.start <= p.start && p.start < $0.end && $0.lang != .neutral })
        render(client)
        return true
    }

    /// F6 (the Japanese IME convention): the focused word in hiragana.  A word
    /// judged English becomes Japanese first, and the engine learns from that.
    private func selectHiragana(_ client: IMKTextInput) -> Bool {
        guard forceFocusedLanguage(.japanese, client) else { return false }
        guard let i = focusedIndex, lastPieces[i].lang == .japanese, let run = runIndex(of: i) else { return true }
        let p = lastPieces[i]
        if let k = p.candidates.firstIndex(of: p.kana) {
            engine.selectCandidate(run: run, index: k)
            render(client)
        }
        return true
    }

    /// F8 / F9: the focused Japanese word in half-width katakana / the typed
    /// keystrokes in full-width alphanumerics.  The engine offers both as the
    /// last candidates of a Japanese run.
    private func selectForm(_ form: Engine.Form, _ client: IMKTextInput) -> Bool {
        guard !engine.isEmpty else { return false }
        beginEditing(client)
        guard let i = focusedIndex, lastPieces[i].lang == .japanese, let run = runIndex(of: i) else { return true }
        engine.selectForm(run: run, form)
        render(client)
        return true
    }

    /// Esc while editing: every run goes back to the converter's first choice.
    private func revertCandidates() {
        var run = 0
        for piece in lastPieces where !piece.candidates.isEmpty {
            if piece.selected != 0 { engine.selectCandidate(run: run, index: 0) }
            run += 1
        }
    }

    /// F7: the focused Japanese word in katakana.
    private func selectKatakana(_ client: IMKTextInput) -> Bool {
        guard !engine.isEmpty else { return false }
        beginEditing(client)
        guard let i = focusedIndex, lastPieces[i].lang == .japanese, let run = runIndex(of: i) else { return true }
        let p = lastPieces[i]
        let kata = String(p.kana.unicodeScalars.map { s -> Character in
            (0x3041...0x3096).contains(s.value) ? Character(UnicodeScalar(s.value + 0x60)!) : Character(s)
        })
        if let k = p.candidates.firstIndex(of: kata) {
            engine.selectCandidate(run: run, index: k)
            render(client)
        }
        return true
    }

    /// Up to 20 characters before and 10 after the caret, read only when
    /// nothing is marked (IMK clients misreport while composing).
    private func surroundingText(_ client: IMKTextInput) -> (String, String) {
        let marked = client.markedRange()
        guard marked.location == NSNotFound || marked.length == 0 else { return ("", "") }
        let sel = client.selectedRange()
        guard sel.location != NSNotFound else { return ("", "") }
        var before = ""
        if sel.location > 0 {
            let start = max(0, sel.location - 20)
            before = client.attributedSubstring(from: NSRange(location: start, length: sel.location - start))?.string ?? ""
        }
        var after = ""
        let total = client.length()
        let from = sel.location + sel.length
        if total != NSNotFound, from < total {
            after = client.attributedSubstring(from: NSRange(location: from, length: min(10, total - from)))?.string ?? ""
        }
        return (before, after)
    }
}
