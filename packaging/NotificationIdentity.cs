// Windows PowerShell 5.1 Add-Type. Operate on a staged copy, never resolve the link.
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;

public static class RustCordNotificationIdentity
{
    private const string AppId = "com.spikehd.dorion";

    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    private class ShellLink { }

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    private struct PropertyKey
    {
        public Guid Format;
        public uint Id;
    }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    private struct PropVariant
    {
        [FieldOffset(0)] public ushort TypeCode;
        [FieldOffset(8)] public IntPtr Text;
    }

    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore
    {
        void GetCount(out uint count);
        void GetAt(uint index, out PropertyKey key);
        void GetValue(ref PropertyKey key, out PropVariant value);
        void SetValue(ref PropertyKey key, ref PropVariant value);
        void Commit();
    }

    [DllImport("ole32.dll", PreserveSig = false)]
    private static extern void PropVariantClear(ref PropVariant value);

    public static string Read(string path) { return Access(path, false); }
    public static void Bind(string path) { Access(path, true); }

    private static string Access(string path, bool bind)
    {
        path = Path.GetFullPath(path);
        if (!String.Equals(Path.GetExtension(path), ".lnk", StringComparison.OrdinalIgnoreCase) ||
            (File.GetAttributes(path) & (FileAttributes.Directory | FileAttributes.ReparsePoint)) != 0)
            throw new InvalidDataException("Expected a regular .lnk file.");

        var link = new ShellLink();
        try
        {
            var file = (IPersistFile)link;
            file.Load(path, bind ? 2 : 0); // STGM_READWRITE / STGM_READ
            var store = (IPropertyStore)link;
            var key = new PropertyKey {
                Format = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), Id = 5
            };
            PropVariant value;
            store.GetValue(ref key, out value);
            string current;
            try
            {
                switch ((VarEnum)value.TypeCode)
                {
                    case VarEnum.VT_EMPTY: current = ""; break;
                    case VarEnum.VT_LPWSTR: current = Marshal.PtrToStringUni(value.Text); break;
                    case VarEnum.VT_BSTR: current = Marshal.PtrToStringBSTR(value.Text); break;
                    default: throw new InvalidDataException("Unexpected AppUserModel.ID type.");
                }
            }
            finally { PropVariantClear(ref value); }
            if (!bind || current == AppId) return current ?? "";
            if (!String.IsNullOrEmpty(current))
                throw new InvalidDataException("Shortcut belongs to a different application.");

            value = new PropVariant {
                TypeCode = (ushort)VarEnum.VT_LPWSTR, Text = Marshal.StringToCoTaskMemUni(AppId)
            };
            try { store.SetValue(ref key, ref value); }
            finally { PropVariantClear(ref value); }
            store.Commit();
            file.Save(path, true);
            return AppId;
        }
        finally { Marshal.FinalReleaseComObject(link); }
    }
}
