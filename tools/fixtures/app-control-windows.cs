// Disposable UI Automation target. Neither window requests activation.
using System;
using System.Drawing;
using System.Windows.Forms;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;

class Fixture : Form {
    [DllImport("user32.dll")]
    static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int w, int h, uint flags);
    protected override bool ShowWithoutActivation { get { return true; } }

    [STAThread]
    static void Main(string[] args) {
        bool draft = args.Length == 2 && args[1] == "--draft";
        if (args.Length != 1 && !draft) return;
        var title = "Spindle fixture " + Process.GetCurrentProcess().Id;
        var target = new Fixture { Text = title, ShowInTaskbar = false, StartPosition = FormStartPosition.Manual, Bounds = new Rectangle(60, 60, 440, 260) };
        var input = new TextBox { AccessibleName = draft ? "Recommendation" : "Sample field", Bounds = new Rectangle(18, 15, 270, 25) };
        var consent = new CheckBox { Text = "Sample flag", Bounds = new Rectangle(18, 50, 190, 30) };
        var submit = new Button { Text = "Apply sample", Bounds = new Rectangle(18, 94, 150, 35) };
        var noop = new Button { Text = "No effect", Bounds = new Rectangle(184, 94, 140, 35) };
        var hidden = new TextBox { AccessibleName = "Protected", UseSystemPasswordChar = true, Bounds = new Rectangle(18, 142, 230, 24) };
        var status = new Label { Text = "Waiting", Bounds = new Rectangle(18, 174, 300, 25) };
        target.Controls.AddRange(new Control[]{input, consent, submit, noop, hidden, status});
        var cover = new Fixture { Text = title + " cover", ShowInTaskbar = false, StartPosition = FormStartPosition.Manual, Bounds = target.Bounds };
        var other = new TextBox { Dock = DockStyle.Top, Text = "Other window" };
        cover.Controls.Add(other);
        int ticks = 0;
        var timer = new Timer { Interval = 50 };
        bool changing = false;
        if (draft) {
            other.AccessibleName = "Recommendation";
            input.TextChanged += delegate { File.AppendAllText(args[0], input.Text + Environment.NewLine); };
            other.TextChanged += delegate {
                if (!changing) File.AppendAllText(args[0]+".events", "other-edit\n");
            };
            consent.CheckedChanged += delegate { File.AppendAllText(args[0]+".events","toggle\n"); };
            input.GotFocus += delegate { File.AppendAllText(args[0]+".events","focus\n"); };
            noop.Click += delegate { File.AppendAllText(args[0]+".events","click\n"); };
        }
        timer.Tick += delegate {
            ticks++;
            changing = true;
            other.Text = "Other window " + ticks;
            changing = false;
            if (draft && ticks % 10 == 0) File.AppendAllText(args[0]+".ticks", ".");
            if(ticks > (draft ? 8200 : 700)) target.Close();
        };
        target.Shown += delegate {
            cover.Show();
            if (draft) {
                // Keep both fixtures behind the user's applications.
                foreach (var form in new[]{cover, target})
                    SetWindowPos(form.Handle, new IntPtr(1), 0,0,0,0, 0x13);
                File.WriteAllText(args[0]+".ready",title);
            }
            timer.Start();
        };
        submit.Click += delegate {
            if (draft) { File.AppendAllText(args[0]+".events","submit\n"); return; }
            status.Text = "Sample saved";
            File.WriteAllText(args[0],input.Text + "/" + consent.Checked + "/" + other.Text);
        };
        Application.Run(target);
    }
}
