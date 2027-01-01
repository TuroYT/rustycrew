import CoreText
import UIKit

/// The tokens of `crates/web/styles/tokens.css` with the same names.
enum Look {
    static let page = both(0xFFFFFF, 0x181B1F)
    static let part = both(0xEFF1F3, 0x1F2327)
    static let ink = both(0x171B1F, 0xEEF1F3)
    static let quiet = both(0x515A62, 0xA7B0B8)
    static let line = both(0x171B1F, 0xEEF1F3).withAlphaComponent(0.18)
    static let turn = both(0xF56A2C, 0xFF7A3C)
    static let turnInk = color(0x1D0B03)
    /// Of the page, which has a theme of its own.
    static let light = color(0xFFFFFF)
    static let dark = color(0x181B1F)

    static func sans(_ size: CGFloat, strong: Bool = false) -> UIFont {
        font("AtkinsonHyperlegibleNext-Regular", strong ? 600 : 400, size)
    }

    static func mono(_ size: CGFloat) -> UIFont {
        font("AtkinsonHyperlegibleMono-ExtraLight", 400, size)
    }

    /// Each of the two files holds every weight, under the name of the one that it starts with.
    /// The size follows the text size of the system.
    private static func font(_ name: String, _ weight: Int, _ size: CGFloat) -> UIFont {
        let variation = UIFontDescriptor.AttributeName(rawValue: kCTFontVariationAttribute as String)
        let axis = 0x7767_6874 // wght
        let font = UIFont(descriptor: UIFontDescriptor(fontAttributes: [.name: name, variation: [axis: weight]]), size: size)
        return UIFontMetrics.default.scaledFont(for: font)
    }

    private static func color(_ hex: UInt32) -> UIColor {
        UIColor(
            red: CGFloat(hex >> 16 & 0xFF) / 255,
            green: CGFloat(hex >> 8 & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255,
            alpha: 1
        )
    }

    private static func both(_ light: UInt32, _ dark: UInt32) -> UIColor {
        UIColor { $0.userInterfaceStyle == .dark ? color(dark) : color(light) }
    }
}

enum ButtonLook { case primary, outline, quiet }

/// Every screen draws with these, so that they look like the web client.
@MainActor
enum Draw {
    static func text(_ text: String, size: CGFloat = 16, color: UIColor = Look.ink) -> UILabel {
        let label = UILabel()
        label.text = text
        label.font = Look.sans(size)
        label.textColor = color
        label.numberOfLines = 0
        label.adjustsFontForContentSizeCategory = true
        return label
    }

    static func note(_ words: String) -> UILabel { text(words, size: 14, color: Look.quiet) }

    static func title(_ words: String) -> UILabel {
        let label = text(words, size: 20)
        label.font = Look.sans(20, strong: true)
        label.accessibilityTraits = .header
        return label
    }

    static func button(_ words: String, _ look: ButtonLook, _ tapped: @escaping @MainActor () -> Void) -> UIButton {
        var style = UIButton.Configuration.filled()
        style.title = words
        style.titleAlignment = .center
        style.cornerStyle = .fixed
        style.background.cornerRadius = 4
        style.contentInsets = NSDirectionalEdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 16)
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { old in
            var new = old
            new.font = Look.sans(16, strong: true)
            return new
        }
        switch look {
        case .primary:
            style.baseBackgroundColor = Look.turn
            style.baseForegroundColor = Look.turnInk
        case .outline, .quiet:
            style.baseBackgroundColor = Look.part
            style.baseForegroundColor = look == .quiet ? Look.quiet : Look.ink
            style.background.strokeColor = Look.line
            style.background.strokeWidth = 1
        }
        let button = UIButton(configuration: style, primaryAction: UIAction { _ in tapped() })
        button.titleLabel?.adjustsFontForContentSizeCategory = true
        button.heightAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        return button
    }

    static func field(_ hint: String) -> UITextField {
        let field = UITextField()
        field.attributedPlaceholder = NSAttributedString(string: hint, attributes: [.foregroundColor: Look.quiet])
        field.font = Look.sans(16)
        field.adjustsFontForContentSizeCategory = true
        field.textColor = Look.ink
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.spellCheckingType = .no
        field.smartDashesType = .no
        field.smartQuotesType = .no
        field.leftView = UIView(frame: CGRect(x: 0, y: 0, width: 12, height: 1))
        field.leftViewMode = .always
        field.clearButtonMode = .whileEditing
        frame(field)
        field.heightAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        return field
    }

    /// The code works once and for a few minutes.
    static func codeField() -> UITextField {
        let field = field("7K2M-9QXD-0HTR")
        code(field)
        return field
    }

    static func code(_ field: UITextField) {
        field.autocapitalizationType = .allCharacters
        field.autocorrectionType = .no
        field.spellCheckingType = .no
        field.smartDashesType = .no
        field.keyboardType = .asciiCapable
    }

    /// A surface with an edge, as of a card.
    static func frame(_ view: UIView) {
        view.backgroundColor = Look.part
        view.layer.cornerRadius = 4
        view.layer.borderWidth = 1
        view.layer.borderColor = Look.line.resolvedColor(with: view.traitCollection).cgColor
        view.registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: UIView, _: UITraitCollection) in
            view.layer.borderColor = Look.line.resolvedColor(with: view.traitCollection).cgColor
        }
    }

    static func column(_ views: [UIView] = [], spacing: CGFloat = 0) -> UIStackView {
        let column = UIStackView(arrangedSubviews: views)
        column.axis = .vertical
        column.spacing = spacing
        return column
    }
}

extension UIStackView {
    func add(_ view: UIView, above: CGFloat = 0) {
        if above > 0, let last = arrangedSubviews.last { setCustomSpacing(above, after: last) }
        addArrangedSubview(view)
    }

    func clear() {
        for view in arrangedSubviews { view.removeFromSuperview() }
    }
}

extension UIView {
    /// Fills the view, or a part of it such as its safe area.
    func fill(_ child: UIView, within guide: UILayoutGuide? = nil) {
        child.translatesAutoresizingMaskIntoConstraints = false
        addSubview(child)
        NSLayoutConstraint.activate([
            child.topAnchor.constraint(equalTo: guide?.topAnchor ?? topAnchor),
            child.bottomAnchor.constraint(equalTo: guide?.bottomAnchor ?? bottomAnchor),
            child.leadingAnchor.constraint(equalTo: guide?.leadingAnchor ?? leadingAnchor),
            child.trailingAnchor.constraint(equalTo: guide?.trailingAnchor ?? trailingAnchor),
        ])
    }
}

/// A group that acts as a button: a name over the line that says where it is.
final class Row: UIControl {
    private let tapped: () -> Void

    init(_ name: String, _ place: UILabel, _ tapped: @escaping () -> Void) {
        self.tapped = tapped
        super.init(frame: .zero)
        let column = Draw.column([Draw.text(name), place], spacing: 2)
        column.isUserInteractionEnabled = false
        column.isLayoutMarginsRelativeArrangement = true
        column.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 16)
        fill(column)
        Draw.frame(self)
        isAccessibilityElement = true
        accessibilityTraits = .button
        self.name = name
        self.place = place
        addAction(UIAction { [weak self] _ in self?.tapped() }, for: .touchUpInside)
    }

    private var name = ""
    private weak var place: UILabel?

    // The place changes while it is shown.
    override var accessibilityLabel: String? {
        get { [name, place?.text].compactMap { $0 }.joined(separator: ", ") }
        set {}
    }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.6 : 1 }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }
}
