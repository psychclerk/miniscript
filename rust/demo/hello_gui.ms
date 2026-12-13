// hello_gui.ms — minimal native-GUI demo for the Rust runtime.
import gui

frame = gui.frame("Hello GUI")
panel = gui.panel(frame)
sizer = gui.boxSizer(panel, 1)

label = gui.label(panel, "Type a name and click Greet:")
sizer.add(label, 0, gui.EXPAND + gui.ALL, 8)

field = gui.textField(panel, "world")
sizer.add(field, 0, gui.EXPAND + gui.ALL, 8)

btn = gui.button(panel, "Greet")
btn.onClick(function()
    msg = "Hello, " + field.getValue() + "!"
    gui.messageBox(msg)
    return null
end function)

app = gui.app
app.setTitle("MiniScript Rust GUI")
app.run()
