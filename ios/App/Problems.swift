import Foundation

/// The sentence of the core: it is written for the user, in the language of the app.
func words(_ error: CoreError) -> String {
    switch error {
    case .BadAddress(let message), .BadCode(let message), .NotALink(let message), .Unreachable(let message),
         .NotAMachine(let message), .Certificate(let message), .Busy(let message), .WrongMachine(let message),
         .CodeRefused(let message), .NotApproved(let message), .AlreadyPaired(let message),
         .UpdateMachine(let message), .UpdateApp(let message), .Dropped(let message), .Offline(let message),
         .NotListed(let message), .BadConnect(let message), .ConnectUnreachable(let message),
         .NotConnect(let message), .Connect(let message), .OtherConnect(let message), .SignedOut(let message),
         .NeedsConnect(let message), .UnknownMachine(let message), .Keystore(let message), .Storage(let message),
         .BadRelease(let message), .Start(let message):
        return message
    }
}

func words(_ route: RouteKind) -> String {
    switch route {
    case .localNetwork: return t("On your network", "Sur votre réseau")
    case .tailscale: return t("On Tailscale", "Sur Tailscale")
    case .direct: return t("Direct", "Direct")
    case .connect: return t("Through Connect", "Via Connect")
    }
}

/// What went wrong, for `addresses`. iOS asks once whether the app may reach the local network, at
/// the first try, and gives no way to read the answer: a refusal looks as if nothing answered.
func words(_ error: Error, addresses: [String] = []) -> String {
    if case ShellError.Failed(let reason) = error { return reason }
    guard let error = error as? CoreError else { return error.localizedDescription }
    let message = words(error)
    guard case .Unreachable = error, addresses.contains(where: { isLocalNetwork(address: $0) }) else {
        return message
    }
    return message + "\n\n" + t(
        "If iOS has just asked whether RustyCrew may find devices on your network, allow it and try again. "
            + "You can change the answer in Settings, Privacy & Security, Local Network.",
        "Si iOS vient de demander si RustyCrew peut rechercher des appareils sur votre réseau, acceptez et réessayez. "
            + "La réponse se change dans Réglages, Confidentialité et sécurité, Réseau local."
    )
}

var failed: String { t("That did not work", "Ça n’a pas marché") }

/// As the button of an alert that only tells something.
var okay: String { "OK" }
