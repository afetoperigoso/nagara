"""Manage launcher entries from Nagara Settings."""

from gi.repository import Gio, GLib, Gtk

from launcher_catalog import KINDS, add_shortcut, catalog, remove_shortcut, set_hidden
from settings_widgets import box, button, folded, label, styled


def style_dialog(dialog):
    dialog.set_name("nagara-settings")
    styled(dialog, "catalog-dialog")
    dialog.set_destroy_with_parent(True)
    if visual := dialog.get_screen().get_rgba_visual():
        dialog.set_visual(visual)


class CatalogDialog(Gtk.Dialog):
    def __init__(self, parent, changed):
        super().__init__(title="Aplicativos do lançador", transient_for=parent,
                         modal=True, use_header_bar=True)
        self.changed = changed
        style_dialog(self)
        self.set_default_size(620, 570)
        styled(self.add_button("Fechar", Gtk.ResponseType.CLOSE), "action")
        self.set_default_response(Gtk.ResponseType.CLOSE)
        self.connect("response", lambda dialog, _response: dialog.destroy())
        content = self.get_content_area()
        content.set_border_width(14)
        content.set_spacing(10)

        top = box(True, 8)
        self.search = styled(Gtk.SearchEntry(placeholder_text="Filtrar aplicativos"), "settings-search")
        self.search.connect("search-changed", self.apply_filter)
        top.pack_start(self.search, True, True, 0)
        top.add(button("Adicionar atalho", self.add_entry, "primary", "list-add-symbolic"))
        content.pack_start(top, False, False, 0)

        self.message = styled(label(), "settings-status")
        self.message.set_no_show_all(True)
        self.message.set_line_wrap(True)
        content.pack_start(self.message, False, False, 0)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.rows = styled(box(), "catalog-list")
        scroll.add(self.rows)
        content.pack_start(scroll, True, True, 0)

        self.refresh_id = 0
        self.monitor = Gio.AppInfoMonitor.get()
        self.monitor_handler = self.monitor.connect("changed", self.queue_refresh)
        self.connect("destroy", self.stop_monitor)
        self.refresh()
        self.show_all()

    def stop_monitor(self, _dialog):
        self.monitor.disconnect(self.monitor_handler)
        if self.refresh_id:
            GLib.source_remove(self.refresh_id)

    def queue_refresh(self, _monitor):
        if not self.refresh_id:
            self.refresh_id = GLib.idle_add(self.refresh_from_monitor)

    def refresh_from_monitor(self):
        self.refresh_id = 0
        self.refresh()
        self.changed()
        return GLib.SOURCE_REMOVE

    def refresh(self):
        for row in self.rows.get_children():
            row.destroy()
        self.entries = []
        for entry in catalog(include_hidden=True):
            row = styled(box(True, 10), "catalog-row")
            image = Gtk.Image.new_from_gicon(entry.icon, Gtk.IconSize.DIALOG)
            image.set_pixel_size(26)
            row.pack_start(image, False, False, 0)
            text = box(spacing=3)
            text.pack_start(label(entry.name, "setting-title"), False, False, 0)
            status = "Oculto · " if entry.hidden else ""
            description = (f"{KINDS[entry.shortcut['kind']]} · {entry.detail}"
                           if entry.shortcut else entry.detail)
            if entry.hidden or entry.shortcut or entry.detail != "Instalado no sistema":
                text.pack_start(label(status + description, "setting-detail"), False, False, 0)
            row.pack_start(text, True, True, 0)
            if entry.shortcut:
                action = button("Apagar", lambda app=entry: self.delete_entry(app))
            else:
                action = button("Restaurar" if entry.hidden else "Ocultar",
                                lambda app=entry: self.change_visibility(app))
            row.pack_end(action, False, False, 0)
            self.rows.pack_start(row, False, False, 0)
            row.show_all()
            row.set_no_show_all(True)
            self.entries.append((entry.terms, row))
        self.empty = styled(label("Nenhum aplicativo encontrado", "setting-detail"), "setting-row")
        self.empty.set_no_show_all(True)
        self.rows.pack_start(self.empty, False, False, 0)
        self.apply_filter()
        return GLib.SOURCE_REMOVE

    def apply_filter(self, *_args):
        query = folded(self.search.get_text()).split()
        found = False
        for terms, row in self.entries:
            matches = all(word in terms for word in query)
            row.set_visible(matches)
            found |= matches
        self.empty.set_visible(not found)

    def save(self, action):
        try:
            action()
        except (OSError, ValueError, GLib.Error) as error:
            self.message.set_text(str(error))
            self.message.show()
            return False
        self.message.hide()
        self.refresh()
        self.changed()
        return True

    def change_visibility(self, entry):
        self.save(lambda: set_hidden(entry.id, not entry.hidden))

    def delete_entry(self, entry):
        confirm = Gtk.MessageDialog(title="Apagar atalho", transient_for=self, modal=True,
                                    message_type=Gtk.MessageType.QUESTION,
                                    buttons=Gtk.ButtonsType.CANCEL,
                                    text=f"Apagar o atalho de {entry.name}?")
        style_dialog(confirm)
        confirm.format_secondary_text("O arquivo ou aplicativo original permanece instalado.")
        action = confirm.add_button("Apagar atalho", Gtk.ResponseType.OK)
        action.get_style_context().add_class("destructive-action")
        confirm.set_default_response(Gtk.ResponseType.CANCEL)
        response = confirm.run()
        confirm.destroy()
        if response == Gtk.ResponseType.OK:
            self.save(lambda: remove_shortcut(entry.id))

    def add_entry(self):
        dialog = Gtk.Dialog(title="Adicionar atalho", transient_for=self,
                            modal=True, use_header_bar=True)
        style_dialog(dialog)
        dialog.set_default_size(500, 410)
        styled(dialog.add_button("Cancelar", Gtk.ResponseType.CANCEL), "action")
        styled(dialog.add_button("Adicionar", Gtk.ResponseType.OK), "primary")
        content = dialog.get_content_area()
        content.set_border_width(14)
        content.set_spacing(9)
        kinds = Gtk.ComboBoxText()
        for key, title in (("file", "Arquivo (.exe, AppImage, .desktop ou executável)"),
                           ("flatpak", "Flatpak instalado"),
                           ("command", "Comando do sistema")):
            kinds.append(key, title)
        kinds.set_active_id("file")
        kinds.get_accessible().set_name("Tipo do atalho")
        name = styled(Gtk.Entry(placeholder_text="Nome do atalho (opcional)"), "settings-search")
        file = Gtk.FileChooserButton(title="Escolher aplicativo", action=Gtk.FileChooserAction.OPEN)
        target = styled(Gtk.Entry(), "settings-search")
        permission = Gtk.CheckButton(label="Permitir a execução do arquivo, se necessário")
        art = Gtk.FileChooserButton(title="Escolher ícone (opcional)", action=Gtk.FileChooserAction.OPEN)
        images = Gtk.FileFilter()
        images.set_name("Imagens")
        images.add_pixbuf_formats()
        art.add_filter(images)
        error = label()
        error.set_line_wrap(True)
        error.get_style_context().add_class("status-error")
        for widget in (file, target, permission, error):
            widget.set_no_show_all(True)
        for widget in (kinds, name, file, target, permission, label("Ícone (opcional)"), art, error):
            content.pack_start(widget, False, False, 0)

        def update_fields(*_args):
            kind = kinds.get_active_id()
            file.set_visible(kind == "file")
            target.set_visible(kind != "file")
            target.set_placeholder_text("ID do Flatpak" if kind == "flatpak" else "Comando e argumentos")
            path = file.get_filename()
            executable = path and not path.lower().endswith((".exe", ".desktop"))
            permission.set_visible(kind == "file" and bool(executable))
            if not permission.get_visible():
                permission.set_active(False)

        kinds.connect("changed", update_fields)
        file.connect("file-set", update_fields)
        content.show_all()
        update_fields()
        while dialog.run() == Gtk.ResponseType.OK:
            kind = kinds.get_active_id()
            value = file.get_filename() if kind == "file" else target.get_text()
            try:
                add_shortcut(kind, name.get_text(), value or "", art.get_filename(), permission.get_active())
            except (OSError, ValueError, GLib.Error) as issue:
                error.set_text(str(issue))
                error.show()
            else:
                self.message.hide()
                self.refresh()
                self.changed()
                break
        dialog.destroy()
