package dev.lampas.replay;

import android.app.Instrumentation;
import android.content.Context;
import android.os.Bundle;
import android.system.Os;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

public final class ReplayInstrumentation extends Instrumentation {
    private Bundle arguments;
    private Context context;

    @Override
    public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        this.arguments = arguments;
        this.context = getContext();
        start();
    }

    @Override
    public void onStart() {
        Thread worker = new Thread(this::runJob, "lampas-replay");
        worker.start();
    }

    private boolean validToken(String token) {
        return token != null && token.matches("[A-Za-z0-9-]+");
    }

    private void writeFailure(File base, String token, Throwable error) {
        if (base == null || !validToken(token)) {
            return;
        }
        try {
            File stderr = new File(base, token + ".stderr");
            try (FileOutputStream stream = new FileOutputStream(stderr)) {
                stream.write(("error " + error + "\n").getBytes(StandardCharsets.UTF_8));
            }
            stderr.setReadable(true, false);
        } catch (Throwable ignored) {
        }
    }

    private void runJob() {
        File base = null;
        String token = null;
        Throwable failure = null;
        int code = 1;
        try {
            base = context.getExternalFilesDir(null);
            if (base == null) {
                throw new IllegalStateException("external files directory is unavailable");
            }
            if (!base.isDirectory() && !base.mkdirs()) {
                throw new IllegalStateException("cannot create " + base);
            }
            if ("init".equals(arguments.getString("action"))) {
                code = 0;
            } else {
                token = arguments.getString("token");
                if (!validToken(token)) {
                    throw new IllegalArgumentException("invalid replay token");
                }
                try {
                    Os.setenv("TMPDIR", context.getCacheDir().getAbsolutePath(), true);
                } catch (Throwable ignored) {
                }
                File argsFile = new File(base, token + ".args");
                List<String> lines = new ArrayList<>();
                try (BufferedReader reader = new BufferedReader(new InputStreamReader(
                        new FileInputStream(argsFile), StandardCharsets.UTF_8))) {
                    String line;
                    while ((line = reader.readLine()) != null) {
                        lines.add(line);
                    }
                }
                File stdout = new File(base, token + ".stdout");
                File stderr = new File(base, token + ".stderr");
                code = ReplayNative.execute(
                        lines.toArray(new String[0]),
                        stdout.getAbsolutePath(),
                        stderr.getAbsolutePath());
                stdout.setReadable(true, false);
                stderr.setReadable(true, false);
            }
        } catch (Throwable error) {
            code = 1;
            failure = error;
            writeFailure(base, token, error);
        }
        Bundle result = null;
        if (failure != null) {
            result = new Bundle();
            result.putString("error", failure.toString());
        }
        final int status = code;
        final Bundle output = result;
        runOnMainSync(() -> finish(status, output));
    }
}
