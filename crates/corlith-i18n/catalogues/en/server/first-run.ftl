# Setting up a new site (`corlith setup`).
first-run-title = Set up your site
first-run-code-intro = This site is not set up yet. Only the person who runs the server can do that, so first a code is needed.
first-run-code-label = Setup code
first-run-code-help = It is in the output of the command `corlith setup` on the server, and in the file { $file } in the plugin directory there.
first-run-code-held =
    Another browser is setting this site up. To go on in this one, choose “Go on in another browser” there. Or load this page again once that browser has done nothing for { $minutes } minutes. Then a new code is in the output of the command `corlith setup` on the server, and in the file { $file } in the plugin directory there.
first-run-code-submit = Continue
first-run-code-wrong = This is not the code. Look at the server’s output again; each code can be used once.
first-run-code-new = There were too many wrong codes. The server has written a new one.
first-run-code-wait =
    { $minutes ->
        [one] Too many wrong codes were sent from your address. Try again in { $minutes } minute.
       *[other] Too many wrong codes were sent from your address. Try again in { $minutes } minutes.
    }
first-run-language = Language
first-run-required = Fill this in.
first-run-unfit = This is too long, or holds characters that cannot be seen.
first-run-choose = Choose one of the answers.
first-run-host = Give the name or the number of the server alone, without http:// and without a path.
first-run-port = A port is a number from 1 to 65535.
first-run-path = Give the path of a file, without ?, # and %.
first-run-path-unwritable = The server cannot write in this folder. Choose another one, or give the server’s account the right to.
first-run-time-zone = This is not a time zone. An example is Europe/Paris.
first-run-proxy = Give the address the proxy has for this server, such as 172.18.0.2 or 10.0.0.0/24.
first-run-address = Give the whole address, with http:// or https:// and without a path, such as https://example.com.
first-run-insecure = Over plain http, passwords can be read on the way. Give an https address, or confirm that you accept this.
first-run-mail-login = A username and a password belong together: give both or neither.
first-run-database-used = This database is in use already: it has accounts, content or a history. Setup changes nothing in it. Choose an empty one.
first-run-database-foreign = This database holds tables of something else. Choose an empty one.
first-run-database-login = The database server does not accept this username and password.
first-run-database-rights = This user may not use this database. Give it all rights on the database first.
first-run-database-name = The database server has no database of this name. Create it first.
first-run-database-host = There is no server of this name.
first-run-database-silent = No database server answered there in time. Check the server’s name and port, and that it accepts connections from this machine.
first-run-database-file = This file cannot be opened as an SQLite database.
first-run-database-failed = The database cannot be used. The server’s log says why.
first-run-unwritable = The server cannot write in the folder { $folder }. Give its account the right to, or make room on the disk, and try again.
first-run-settings-there = The settings file { $file } is there already, and setup never writes over one it did not make. Move it away and try again.
first-run-tables-failed = The tables of the site could not be made. What is done stays, and nothing is finished: try again, or choose another database. The server’s log says why.
first-run-failed = The site could not be set up. Nothing is finished: try again. The server’s log says why.
first-run-not-started = The site is set up, but it could not be started. The server’s log says why. Start it with `corlith serve` and sign in.
first-run-busy = The site is being set up at this moment.
