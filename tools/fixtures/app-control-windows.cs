// Disposable UI Automation target. Neither window requests activation.
using System;
using System.Drawing;
using System.Windows.Forms;
using System.Diagnostics;
using System.IO;

class Fixture : Form {
    protected override bool ShowWithoutActivation { get { return true; } }

    [STAThread]
    static void Main(string[] args) {
        if (args.Length != 1) return;
        var title = "Spindle fixture " + Process.GetCurrentProcess().Id;
        var target = new Fixture { Text = title, ShowInTaskbar = false, StartPosition = FormStartPosition.Manual, Bounds = new Rectangle(60, 60, 440, 260) };
        var input = new TextBox { AccessibleName = "Sample field", Bounds = new Rectangle(18, 15, 270, 25) };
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
        timer.Tick += delegate { ticks++; other.Text = "Other window " + ticks; if(ticks > 700) target.Close(); };
        target.Shown += delegate { cover.Show(); timer.Start(); };
        submit.Click += delegate {
            status.Text = "Sample saved";
            File.WriteAllText(args[0],input.Text + "/" + consent.Checked + "/" + other.Text);
        };
        Application.Run(target);
    }
}
