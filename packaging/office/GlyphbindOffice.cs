// The Glyphbind tab in Word, Excel and PowerPoint: the open document as a PDF with its links,
// bookmarks and tags, e-mailed, merged into one PDF per record, or made smaller / PDF/A; and a
// PDF's comments brought back into Word. The PDF itself is written by Office; everything after
// that is done by glyphbind.exe beside this file's folder.
//
// One COM add-in for 32-bit, 64-bit and ARM Office (.NET Framework 4, part of Windows). Built by
// build.ps1 with the compiler Windows carries, so only C# 5 here. Registered for the current user
// by `glyphbind office-addin` (crates/glyphbind-core/src/officeaddin.rs).
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Glyphbind for Office")]
[assembly: AssemblyCompany("Kishan Tiwari")]
[assembly: AssemblyVersion("1.0.0.0")]
[assembly: ComVisible(false)]

namespace Glyphbind
{
    // The two interfaces Office calls, declared here so that no Office assembly is needed.
    [ComImport, Guid("B65AD801-ABAF-11D0-BB8B-00A0C90F2744"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
    public interface IDTExtensibility2
    {
        [DispId(1)] void OnConnection([In, MarshalAs(UnmanagedType.IDispatch)] object application, [In] int mode, [In, MarshalAs(UnmanagedType.IDispatch)] object addIn, [In, MarshalAs(UnmanagedType.SafeArray, SafeArraySubType = VarEnum.VT_VARIANT)] ref Array custom);
        [DispId(2)] void OnDisconnection([In] int mode, [In, MarshalAs(UnmanagedType.SafeArray, SafeArraySubType = VarEnum.VT_VARIANT)] ref Array custom);
        [DispId(3)] void OnAddInsUpdate([In, MarshalAs(UnmanagedType.SafeArray, SafeArraySubType = VarEnum.VT_VARIANT)] ref Array custom);
        [DispId(4)] void OnStartupComplete([In, MarshalAs(UnmanagedType.SafeArray, SafeArraySubType = VarEnum.VT_VARIANT)] ref Array custom);
        [DispId(5)] void OnBeginShutdown([In, MarshalAs(UnmanagedType.SafeArray, SafeArraySubType = VarEnum.VT_VARIANT)] ref Array custom);
    }

    [ComImport, Guid("000C0396-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
    public interface IRibbonExtensibility
    {
        [DispId(1)] [return: MarshalAs(UnmanagedType.BStr)] string GetCustomUI([In, MarshalAs(UnmanagedType.BStr)] string ribbonId);
    }

    [ComVisible(true), Guid("5D0C3B0E-6E0B-4F0B-9C55-3F1E7A2B8D64"), ProgId("Glyphbind.OfficeAddin"), ClassInterface(ClassInterfaceType.AutoDispatch)]
    public class Connect : IDTExtensibility2, IRibbonExtensibility
    {
        private dynamic app;

        public void OnConnection(object application, int mode, object addIn, ref Array custom) { app = application; }
        public void OnDisconnection(int mode, ref Array custom) { app = null; }
        public void OnAddInsUpdate(ref Array custom) { }
        public void OnStartupComplete(ref Array custom) { }
        public void OnBeginShutdown(ref Array custom) { }

        // ---- The ribbon ----

        public string GetCustomUI(string ribbonId)
        {
            bool word = ribbonId.StartsWith("Microsoft.Word"), excel = ribbonId.StartsWith("Microsoft.Excel");
            if (!word && !excel && !ribbonId.StartsWith("Microsoft.PowerPoint")) return null; // e.g. Outlook
            using (StreamReader r = new StreamReader(Assembly.GetExecutingAssembly().GetManifestResourceStream("ribbon.xml")))
            {
                string xml = r.ReadToEnd();
                return Keep(Keep(xml, "word", word), "excel", excel);
            }
        }

        // The parts of ribbon.xml between <!--name--> and <!--/name-->, kept or taken out.
        private static string Keep(string xml, string name, bool keep)
        {
            string from = "<!--" + name + "-->", to = "<!--/" + name + "-->";
            for (int a; (a = xml.IndexOf(from)) >= 0; )
            {
                int b = xml.IndexOf(to, a);
                xml = xml.Substring(0, a) + (keep ? xml.Substring(a + from.Length, b - a - from.Length) : "") + xml.Substring(b + to.Length);
            }
            return xml;
        }

        private class Pictures : AxHost
        {
            private Pictures() : base("59EE46BA-677D-4d20-BF10-8D8067CB8B33") { }
            public static object Of(Image image) { return GetIPictureDispFromPicture(image); }
        }

        public object LoadImage(string name)
        {
            if (name == "small") return Pictures.Of(Small());
            return Pictures.Of(new Bitmap(Assembly.GetExecutingAssembly().GetManifestResourceStream(name)));
        }

        // Office has no icon for a smaller file that all three programs share: a page, pressed from both sides.
        private static Bitmap Small()
        {
            var b = new Bitmap(32, 32);
            using (var g = Graphics.FromImage(b))
            using (var ink = new Pen(Color.FromArgb(79, 70, 229), 3))
            using (var edge = new Pen(Color.FromArgb(90, 90, 90), 1))
            {
                g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
                g.FillRectangle(Brushes.White, 5, 2, 21, 27);
                g.DrawRectangle(edge, 5, 2, 21, 27);
                g.DrawLine(ink, 16, 4, 16, 10);
                g.DrawLines(ink, new[] { new Point(11, 7), new Point(16, 12), new Point(21, 7) });
                g.DrawLine(ink, 16, 27, 16, 21);
                g.DrawLines(ink, new[] { new Point(11, 24), new Point(16, 19), new Point(21, 24) });
            }
            return b;
        }

        // ---- Preferences (HKCU\Software\Glyphbind\Office) ----

        private const string Key = @"HKEY_CURRENT_USER\Software\Glyphbind\Office";

        private static bool Pref(string name)
        {
            object v = Registry.GetValue(Key, name, null);
            return v is int ? (int)v != 0 : name != "PdfA";
        }

        public bool GetPref(object control) { return Pref(((dynamic)control).Tag); }
        public void SetPref(object control, bool on) { Registry.SetValue(Key, ((dynamic)control).Tag, on ? 1 : 0, RegistryValueKind.DWord); }

        // ---- Buttons ----

        public void CreatePdf(object control) { Try(delegate { Create(null); }); }
        public void Smaller(object control) { Try(delegate { Create("optimize"); }); }
        public void Archive(object control) { Try(delegate { Create("pdfa"); }); }
        public void Mail(object control) { Try(MailPdf); }
        public void Merge(object control) { Try(MergePdfs); }
        public void ImportComments(object control) { Try(BringComments); }
        public void OpenGlyphbind(object control) { Try(delegate { Process.Start(Program("glyphbind-app.exe")); }); }

        private static void Try(Action what)
        {
            Cursor.Current = Cursors.WaitCursor;
            try { what(); }
            catch (Exception e)
            {
                Exception inner = e.InnerException ?? e;
                MessageBox.Show(inner.Message, "Glyphbind", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            }
            finally { Cursor.Current = Cursors.Default; }
        }

        private void Create(string after)
        {
            string path = AskPath();
            if (path == null) return;
            Export(path, after);
            if (Pref("Open")) Process.Start(Program("glyphbind-app.exe"), Quote(path));
        }

        // The document as it stands (saved or not), written to `path`.
        public void Export(string path, string after)
        {
            // Written beside its place first: a PDF open elsewhere, or a failed export, costs nothing.
            string made = Path.Combine(Path.GetTempPath(), "glyphbind-" + Guid.NewGuid().ToString("N") + ".pdf");
            string done = made + ".out.pdf";
            try
            {
                switch ((string)app.Name)
                {
                    case "Microsoft Word":
                        app.ActiveDocument.ExportAsFixedFormat(made, 17, false, 0, 0, 1, 1, 0, Pref("Info"), true, Pref("Bookmarks") ? 1 : 0, Pref("Tags"), true, false);
                        break;
                    case "Microsoft Excel":
                        dynamic what = Pref("Workbook") ? app.ActiveWorkbook : app.ActiveSheet;
                        what.ExportAsFixedFormat(0, made, 0, Pref("Info"), false);
                        break;
                    default:
                        app.ActivePresentation.SaveCopyAs(made, 32);
                        break;
                }
                string last = made;
                if (Pref("Links")) Run("links", made, made);
                if (string.IsNullOrEmpty(after)) after = Pref("PdfA") ? "pdfa" : null;
                if (after != null) { Run(after, made, done); last = done; }
                File.Copy(last, path, true);
            }
            finally
            {
                File.Delete(made);
                File.Delete(done);
            }
        }

        private dynamic Current()
        {
            dynamic open = app.Name == "Microsoft Word" ? app.Documents : app.Name == "Microsoft Excel" ? app.Workbooks : app.Presentations;
            if (open.Count == 0) throw new InvalidOperationException("Open a document first.");
            return app.Name == "Microsoft Word" ? app.ActiveDocument : app.Name == "Microsoft Excel" ? app.ActiveWorkbook : app.ActivePresentation;
        }

        private string AskPath()
        {
            dynamic doc = Current();
            using (SaveFileDialog d = new SaveFileDialog())
            {
                d.Title = "Save as Glyphbind PDF";
                d.Filter = "PDF document|*.pdf";
                d.FileName = Path.GetFileNameWithoutExtension((string)doc.Name) + ".pdf";
                string folder = (string)doc.Path;
                if (Directory.Exists(folder)) d.InitialDirectory = folder; // (OneDrive gives a web address)
                return d.ShowDialog() == DialogResult.OK ? d.FileName : null;
            }
        }

        private void MailPdf()
        {
            string dir = Path.Combine(Path.GetTempPath(), "Glyphbind mail");
            Directory.CreateDirectory(dir);
            string path = Path.Combine(dir, Path.GetFileNameWithoutExtension((string)Current().Name) + ".pdf");
            Export(path, null);
            Cursor.Current = Cursors.Default;
            uint r = MapiMail.New(path);
            // 1: the user closed the message without sending it.
            if (r > 1)
            {
                Process.Start("explorer.exe", "/select," + Quote(path));
                MessageBox.Show("No e-mail program on this computer takes attachments from Office. The PDF is shown in its folder: drag it into your message.", "Glyphbind", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        }

        // Word's mail merge, one PDF per record.
        private void MergePdfs()
        {
            Current();
            dynamic doc = app.ActiveDocument;
            if ((int)doc.MailMerge.State != 2)
                throw new InvalidOperationException("Set up the mail merge first (Mailings: Start Mail Merge, then Select Recipients).");
            // Office's own folder window, at the letter's folder.
            dynamic pick = app.FileDialog[4];
            pick.Title = "Folder for the PDFs, one for each record";
            string here = (string)doc.Path;
            if (Directory.Exists(here)) pick.InitialFileName = here + "\\";
            if ((int)pick.Show() == 0) return;
            string folder = (string)pick.SelectedItems.Item(1);
            int n = MergeTo(folder);
            MessageBox.Show(n + " PDFs written to " + folder, "Glyphbind", MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        public int MergeTo(string folder)
        {
            dynamic doc = app.ActiveDocument;
            dynamic merge = doc.MailMerge, source = merge.DataSource;
            string name = Path.GetFileNameWithoutExtension((string)doc.Name);
            int first = source.FirstRecord, end = source.LastRecord, n = 0;
            source.ActiveRecord = -5; // the last record
            int count = source.ActiveRecord;
            Exception failed = null;
            try
            {
                for (int i = 1; i <= count; i++)
                {
                    source.ActiveRecord = i;
                    if ((int)source.ActiveRecord != i || !Included(source)) continue;
                    source.FirstRecord = i;
                    source.LastRecord = i;
                    merge.Destination = 0; // a new document
                    try { merge.Execute(false); }
                    catch (COMException e) { failed = e; continue; } // an empty record, such as a blank last line
                    dynamic one = app.ActiveDocument;
                    if ((string)one.FullName == (string)doc.FullName) continue; // nothing came of it
                    try { Export(Path.Combine(folder, name + " " + i.ToString("000") + ".pdf"), null); n++; }
                    finally { one.Close(0); doc.Activate(); }
                }
            }
            finally
            {
                source.FirstRecord = first;
                source.LastRecord = end;
            }
            if (n == 0 && failed != null) throw failed;
            return n;
        }

        // Ticked in the list of recipients. A plain text source has no such ticks: every record goes.
        private static bool Included(dynamic source)
        {
            try { return !(source.Included is bool) || (bool)source.Included; }
            catch (COMException) { return true; }
        }

        // A reviewer's comments in a PDF become Word comments on the same words.
        private void BringComments()
        {
            Current();
            using (OpenFileDialog d = new OpenFileDialog())
            {
                d.Title = "PDF with comments on this document";
                d.Filter = "PDF document|*.pdf";
                if (d.ShowDialog() != DialogResult.OK) return;
                int[] n = CommentsFrom(d.FileName);
                MessageBox.Show(n[0] + " comments added" + (n[1] > 0 ? "; " + n[1] + " of them at the start of the document, since their words were not found in it" : "") + ".", "Glyphbind", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        }

        // Returns how many were added, and how many of those found no words to stand on.
        public int[] CommentsFrom(string pdf)
        {
            dynamic doc = app.ActiveDocument;
            string list = Path.GetTempFileName(), tsv = list + ".tsv";
            int added = 0, lost = 0;
            try
            {
                RunTool("comments " + Quote(pdf) + " --export " + Quote(tsv));
                foreach (string line in File.ReadAllLines(tsv, Encoding.UTF8))
                {
                    string[] c = line.Split('\t'); // page, author, the words marked, the comment
                    if (c.Length < 4) continue;
                    dynamic at = Find(doc, c[2]);
                    string text = c[3] == "" ? "(marked)" : c[3];
                    if (at == null)
                    {
                        at = doc.Range(0, 0);
                        text = "Page " + c[0] + (c[2] == "" ? "" : ", \u201C" + c[2] + "\u201D") + ": " + text;
                        lost++;
                    }
                    dynamic made = doc.Comments.Add(at, text);
                    if (c[1] != "") made.Author = c[1];
                    added++;
                }
            }
            finally
            {
                File.Delete(list);
                File.Delete(tsv);
            }
            return new int[] { added, lost };
        }

        // The words in the document. Word looks for 255 characters at most, so a long quote is
        // found by its beginning and its end.
        private static dynamic Find(dynamic doc, string words)
        {
            words = words.Trim();
            if (words.Length < 3) return null;
            string head = words.Length > 100 ? words.Substring(0, 100) : words;
            dynamic range = doc.Content;
            if (!Look(range, head)) return null;
            if (words.Length > 100)
            {
                dynamic rest = doc.Range(range.End, Math.Min((int)range.End + 2 * words.Length, (int)doc.Content.End));
                if (Look(rest, words.Substring(Math.Max(100, words.Length - 60)))) range.End = rest.End;
            }
            return range;
        }

        private static bool Look(dynamic range, string text)
        {
            range.Find.ClearFormatting();
            // "^" starts a code in Word's Find; forward, no wrapping round.
            return (bool)range.Find.Execute(text.Replace("^", "^^"), true, false, false, false, false, true, 0, false);
        }

        // ---- Glyphbind's own programs ----

        private static string Program(string name)
        {
            // This file is in Glyphbind's "office" folder.
            string here = Path.GetDirectoryName(new Uri(Assembly.GetExecutingAssembly().CodeBase).LocalPath);
            string p = Path.Combine(Path.GetDirectoryName(here), name);
            if (!File.Exists(p)) throw new FileNotFoundException("Glyphbind is no longer in " + Path.GetDirectoryName(here) + ". Install it again, or open Glyphbind and choose Help: Add the Glyphbind tab to Office.");
            return p;
        }

        private static string Quote(string path) { return "\"" + path + "\""; }

        private static void Run(string command, string input, string output) { RunTool(command + " " + Quote(input) + " " + Quote(output)); }

        private static void RunTool(string arguments)
        {
            ProcessStartInfo i = new ProcessStartInfo(Program("glyphbind.exe"), arguments);
            i.UseShellExecute = false;
            i.CreateNoWindow = true;
            i.RedirectStandardError = true;
            i.StandardErrorEncoding = Encoding.UTF8;
            using (Process p = Process.Start(i))
            {
                string err = p.StandardError.ReadToEnd();
                p.WaitForExit();
                if (p.ExitCode != 0) throw new InvalidOperationException(err.Trim() == "" ? "Glyphbind could not finish the PDF." : err.Trim());
            }
        }
    }

    // A new message with one attachment in the user's own mail program (Simple MAPI). Nothing is
    // sent: the message opens for the user to address and send.
    internal static class MapiMail
    {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct FileDesc { public int reserved, flags, position; public string path, name; public IntPtr type; }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct Message { public int reserved; public string subject, text, type, date, conversation; public int flags; public IntPtr originator; public int recipCount; public IntPtr recips; public int fileCount; public IntPtr files; }

        [DllImport("mapi32.dll", CharSet = CharSet.Unicode)]
        private static extern uint MAPISendMailW(IntPtr session, IntPtr window, ref Message message, int flags, int reserved);

        public static uint New(string path)
        {
            FileDesc f = new FileDesc();
            f.position = -1;
            f.path = path;
            f.name = Path.GetFileName(path);
            IntPtr p = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(FileDesc)));
            Marshal.StructureToPtr(f, p, false);
            try
            {
                Message m = new Message();
                m.subject = Path.GetFileNameWithoutExtension(path);
                m.fileCount = 1;
                m.files = p;
                return MAPISendMailW(IntPtr.Zero, IntPtr.Zero, ref m, 0x8 | 0x1, 0); // a dialog, logging on if needed
            }
            catch (Exception) { return 2; } // no MAPI here
            finally
            {
                Marshal.DestroyStructure(p, typeof(FileDesc));
                Marshal.FreeHGlobal(p);
            }
        }
    }
}
