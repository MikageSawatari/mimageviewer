// S0 helper: a stand-in process named mimageviewer.exe that crashes with an
// access violation, to check that WER LocalDumps for mimageviewer.exe writes a
// dump that the runner can collect. It is compiled inside Windows Sandbox
// with the .NET Framework csc.exe and never runs outside it.
using System;
using System.Runtime.InteropServices;

static class Crasher
{
    static int Main()
    {
        Console.WriteLine("s0 crasher: reading address zero");
        return Marshal.ReadInt32(IntPtr.Zero);
    }
}
