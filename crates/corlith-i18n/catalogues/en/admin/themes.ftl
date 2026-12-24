### The theme administration: the theme list and a theme's settings. Plugin words shared with the
### plugin administration (dialogs, trust labels) are in plugins.ftl.

admin-themes-title = Themes
admin-themes-description = How the public pages look. A theme is a signed package of stylesheets, images and fonts that Corlith checks and serves itself: it cannot run code, reach data or style the administration or the sign-in form.
admin-themes-install-heading = Install a theme
admin-themes-package-label = Theme package
admin-themes-package-help = A .tar.gz package containing plugin.toml (kind = "theme"), its assets/ and its signature, at most { $limit }.
admin-themes-none = No theme is installed. The site uses the built-in look.
admin-themes-built-in = The site uses the built-in look.
admin-themes-use-built-in = Use the built-in look
admin-themes-used = Used by the site
admin-themes-previewing = Previewing
admin-themes-previewing-title = Previewing: { $name }
admin-themes-end-preview = End preview
admin-themes-use = Use on the site
admin-themes-preview = Preview
admin-themes-enable-theme = Enable theme
admin-themes-uninstall-message = The theme's package is removed. If the site uses it, the built-in look takes its place.
admin-themes-cannot-use = This theme cannot be used
admin-themes-meta = Zones: { $zones } · Item pages: { $item }
admin-themes-author = · by { $author }
admin-themes-no-packages = Installing, enabling and removing theme packages needs the plugin administration permission.
admin-themes-unsigned-body = This site accepts unsigned and untrusted packages. Use this only for development.

## A theme's settings.
admin-themes-settings-title = Settings of { $id }
admin-themes-settings-description = Colours and fonts are checked when you save: text that would be hard to read (below WCAG AA contrast) is refused.
admin-themes-settings-back = Back to themes
admin-themes-colours = Colours
admin-themes-fonts = Fonts
admin-themes-options = Options
admin-themes-logo = Logo
admin-themes-no-logo = No logo
admin-themes-logo-help = A public image of the media library, shown beside the site's name.
admin-themes-contrast = Contrast
admin-themes-pair = { $foreground } on { $background }
admin-themes-ratio-none = not a colour
admin-themes-too-low = too low
admin-themes-enough = enough
admin-themes-default = Default: { $value }
admin-themes-token-text = Text
admin-themes-token-muted = Secondary text
admin-themes-token-background = Background
admin-themes-token-surface = Surfaces
admin-themes-token-accent = Accent
admin-themes-token-accent-text = Text on the accent
admin-themes-token-link = Links
admin-themes-token-body-font = Body text
admin-themes-token-heading-font = Headings
admin-themes-dark = Colours for dark mode
admin-themes-dark-own = Set colours for visitors who use dark mode
admin-themes-dark-own-help = Their system asks for a dark colour scheme. Without this, everyone sees the colours above.
admin-themes-dark-declared = The theme has colours of its own for visitors whose system asks for a dark colour scheme. Change any of them here.
admin-themes-dark-label = { $token } (dark mode)
admin-themes-dark-contrast = Contrast in dark mode
