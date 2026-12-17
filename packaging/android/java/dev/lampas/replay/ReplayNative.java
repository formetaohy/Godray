package dev.lampas.replay;

final class ReplayNative {
    static {
        System.loadLibrary("lampas_replay");
    }

    static native int execute(String[] arguments, String stdoutPath, String stderrPath);
}
