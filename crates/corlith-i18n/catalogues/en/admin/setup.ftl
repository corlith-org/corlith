### `corlith setup`: the steps that make a new site. What is wrong with an answer comes from the
### server (`server/first-run.ftl`).

setup-title = Set up your site
setup-steps = Steps
setup-step = Step { $number } of { $count }
setup-continue = Continue
setup-finish = Set up the site
setup-working = The site is being set up. This can take a minute.
setup-working-elsewhere = This page goes on by itself.
setup-problem = The site could not be set up yet
setup-problem-change = Change this answer
setup-exposed-title = This connection is not encrypted
setup-exposed = Whoever is on the way between you and the server can read what you type here, passwords included. Use https or an SSH tunnel if you can.
setup-take-over = Go on in another browser
setup-take-over-description = This one is then no longer let in once the other has the code.
setup-take-over-title = Another browser can go on
setup-take-over-ready = A new code is in the output of the command `corlith setup` on the server, and in the file .setup-code in the plugin directory there. Open this address in the other browser and give it. It works for 15 minutes.
setup-host = Server
setup-port = Port
setup-port-description = Leave it empty for the usual one.
setup-username = Username
setup-password = Password
setup-password-kept = One was given already. Leave this empty to keep it.

setup-language = Language
setup-language-label = Which language is the site in?

setup-database = Database
setup-database-kind = Where is the site’s data kept?
setup-database-sqlite = One file on this server, with nothing else to install. Right for most sites.
setup-database-path = File
setup-database-path-description = On the server, from the folder it runs in. It is made if it is not there.
setup-database-name = Name of the database
setup-database-name-description = An empty database that exists already.

setup-site = Site
setup-site-name = Name of the site
setup-site-address = Address
setup-site-address-description = What visitors type, such as https://example.com.
setup-site-insecure = Use the site without encryption
setup-site-insecure-description = Over http, passwords can be read on the way. You can leave this out for an address of this machine alone.
setup-site-zone = Time zone
setup-site-zone-description = Times are shown and content is published on this clock.
setup-site-reached = How do visitors reach the server?
setup-site-direct = Directly
setup-site-proxy = Through a proxy
setup-site-proxy-description = A web server or a load balancer before this one, which often provides https.
setup-site-proxy-address = Address of the proxy
setup-site-proxy-address-description = As this server sees it. Only this address is believed when it says who a visitor is.

setup-mail = Mail
setup-mail-how = How does the site send mail?
setup-mail-later = Decide later
setup-mail-later-description = Until then nobody can sign up or ask for a new password by mail.
setup-mail-smtp = Through a mail server (SMTP)
setup-mail-tls = Encryption
setup-mail-start-tls = STARTTLS (usually port 587)
setup-mail-implicit = TLS from the start (usually port 465)
setup-mail-from = Sender
setup-mail-from-description = The address messages come from.

setup-start = Starting point
setup-start-label = What is on the site at first?
setup-start-empty = Nothing
setup-start-empty-description = You begin with an article and a page type and no items.
setup-start-example = A small example
setup-start-example-description = A few made-up articles and pages, to look around. You can delete them later.

setup-administrator = Administrator
setup-administrator-email = Email address
setup-administrator-password-description = Long is better than complicated: a few words that do not belong together are good.
setup-administrator-show = Show the password
setup-administrator-two-step = After this you are signed in, and are offered two-step sign-in.
