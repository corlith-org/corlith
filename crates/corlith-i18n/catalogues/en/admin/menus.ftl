### Menus: navigation menus and the shared tree editor.

admin-menus-tree-up = Move up
admin-menus-tree-down = Move down
admin-menus-tree-indent = Indent
admin-menus-tree-outdent = Outdent
admin-menus-tree-where-top = position { $position } of { $count } at the top level
admin-menus-tree-where-below = position { $position } of { $count } below { $parent }
admin-menus-tree-moved = { $name } moved { $direction ->
    [up] up
    [down] down
    [in] in
   *[other] out
}: now { $where }.
admin-menus-tree-move-label = { $verb }: { $label }

## One link.
admin-menus-kind-item = A content item
admin-menus-kind-term = A term
admin-menus-kind-path = A page on this site
admin-menus-kind-url = A web address
admin-menus-link-text = Link text
admin-menus-link-text-help = Leave empty to show the title of the item or term.
admin-menus-links-to = Links to
admin-menus-content-item = Content item
admin-menus-term = Term
admin-menus-path = Path
admin-menus-path-help = A path on this site, like /about.
admin-menus-web-address = Web address
admin-menus-web-address-help = An http(s) address, or a mailto: or tel: link.
admin-menus-show-link = Show this link

## The tree editor of a menu.
admin-menus-no-item = No item chosen
admin-menus-no-term = No term chosen
admin-menus-item = Item: { $title }
admin-menus-term-link = Term: { $title }
admin-menus-item-missing = an item you cannot see, or a missing one
admin-menus-key-missing = { $key }, which names nothing you can see
admin-menus-page = Page: { $path }
admin-menus-address = Address: { $url }
admin-menus-untitled = Untitled link
admin-menus-link = Link
admin-menus-added = { $name } added at the end of the top level.
admin-menus-count = { NUMBER($total, useGrouping: "false") } of { NUMBER($max, useGrouping: "false") } links, up to { NUMBER($depth, useGrouping: "false") } levels deep.
admin-menus-no-links = This menu has no links yet.
admin-menus-hidden = Hidden
admin-menus-edit-link = Edit: { $name }
admin-menus-remove-link = Remove: { $name }
admin-menus-removed = { $name } removed.
admin-menus-remove-title = Remove { $name }?
admin-menus-remove-message = { $count ->
    [one] The { NUMBER($count, useGrouping: "false") } link below it is removed too.
   *[other] The { NUMBER($count, useGrouping: "false") } links below it are removed too.
}
admin-menus-add-link = Add a link
admin-menus-add-link-button = Add link

## The menu pages.
admin-menus-form-title = Menu: { $label }
admin-menus-form-description = Key { $name }. Links are shown in this order, nested links below their parent.
admin-menus-unsaved = These changes are not saved yet. Press Save to keep them.
admin-menus-leave-title = Leave without saving?
admin-menus-leave = The changes to this menu are not saved. They are lost when you leave this page.
admin-menus-leave-confirm = Leave without saving
admin-menus-name-shown = Name shown
admin-menus-back = Back to the menus
admin-menus-add = Add a menu
admin-menus-key = Key
admin-menus-key-help = Lower case letters, digits, underscores and hyphens. It cannot be changed later.
admin-menus-add-button = Add menu
admin-menus-title = Menus
admin-menus-description = Navigation shown on the public site. The main menu is in the header, the footer menu in the footer.
admin-menus-empty = There are no menus.
admin-menus-menu = Menu
admin-menus-links = Links
admin-menus-kind = Kind
admin-menus-built-in = Built in
admin-menus-custom = Custom
admin-menus-delete = Delete the menu { $label }
admin-menus-delete-title = Delete the menu { $label }?
admin-menus-delete-message = The menu and all its links are deleted for good.
