// Registers the bundle as an input source and enables its modes, so that a
// fresh install (or an update) shows up in the input menu without logout.
import Carbon
import Foundation

enum InputSourceRegistration {
    static let parentID = "com.azally.inputmethod.Kswime"
    static let modeIDs = ["com.azally.inputmethod.Kswime.auto", "com.azally.inputmethod.Kswime.direct"]

    static func registerAndEnable() {
        let url = Bundle.main.bundleURL as CFURL
        let status = TISRegisterInputSource(url)
        if status != noErr {
            print("TISRegisterInputSource failed: \(status)")
        }
        // An update must not change which modes the user has in the menu: the
        // direct mode is switched on only by a first install (nothing of
        // Kswime enabled yet).  The parent and the automatic mode are always
        // enabled, so an update can never leave the input method unreachable.
        func sources(_ id: String) -> [TISInputSource] {
            let filter = [kTISPropertyInputSourceID as String: id] as CFDictionary
            return TISCreateInputSourceList(filter, true)?.takeRetainedValue() as? [TISInputSource] ?? []
        }
        func isEnabled(_ source: TISInputSource) -> Bool {
            guard let p = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsEnabled) else { return false }
            return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(p).takeUnretainedValue())
        }
        let firstInstall = !([parentID] + modeIDs).contains { sources($0).contains(where: isEnabled) }
        for id in [parentID] + modeIDs {
            if id.hasSuffix(".direct"), !firstInstall {
                print("keep \(id) as it is")
                continue
            }
            for source in sources(id) {
                let s = TISEnableInputSource(source)
                print("enable \(id): \(s == noErr ? "ok" : "status \(s)")")
            }
        }
        // refresh the input menu
        let task = Process()
        task.launchPath = "/usr/bin/killall"
        task.arguments = ["TextInputMenuAgent"]
        try? task.run()
    }
}
