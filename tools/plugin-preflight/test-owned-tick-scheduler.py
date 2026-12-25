"""Verify the owned tick scheduler against clean-room API shapes, without a Paper JAR."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

jdk = Path(sys.argv[1]).resolve(strict=True)
suffix = ".exe" if os.name == "nt" else ""
here = Path(__file__).resolve().parent
env = {key: os.environ[key] for key in ("SystemRoot",) if key in os.environ}
sources = {
    "org/bukkit/plugin/java/JavaPlugin.java": """
        package org.bukkit.plugin.java;
        public class JavaPlugin {
            private boolean enabled = true;
            public boolean isEnabled() { return enabled; }
            public void setEnabled(boolean enabled) { this.enabled = enabled; }
        }
    """,
    "org/bukkit/scheduler/BukkitTask.java": """
        package org.bukkit.scheduler;
        import org.bukkit.plugin.java.JavaPlugin;
        public interface BukkitTask {
            int getTaskId(); JavaPlugin getOwner(); boolean isSync();
            boolean isCancelled(); void cancel();
        }
    """,
    "org/bukkit/scheduler/BukkitScheduler.java": """
        package org.bukkit.scheduler;
        import org.bukkit.plugin.java.JavaPlugin;
        public interface BukkitScheduler {
            BukkitTask runTask(JavaPlugin owner, Runnable callback);
            void cancelTasks(JavaPlugin owner);
        }
    """,
    "SchedulerProbe.java": """
        import java.util.ArrayList;
        import java.util.List;
        import org.bukkit.plugin.java.JavaPlugin;
        import org.bukkit.scheduler.BukkitTask;
        final class SchedulerProbe {
            static void require(boolean value) {
                if (!value) throw new AssertionError();
            }
            static void refusesDrift(boolean disable) {
                var thread = Thread.currentThread();
                var owner = new JavaPlugin();
                var ownerLoader = owner.getClass().getClassLoader();
                var hostLoader = new ClassLoader(ownerLoader) {};
                var foreignLoader = new ClassLoader(ownerLoader) {};
                var host = new PaperOwnedTickScheduler(owner);
                var view = host.view();
                thread.setContextClassLoader(ownerLoader);
                view.runTask(owner, () -> {
                    if (disable) owner.setEnabled(false);
                    else thread.setContextClassLoader(foreignLoader);
                });
                var later = view.runTask(owner, () -> { throw new AssertionError("task ran after owner drift"); });
                thread.setContextClassLoader(hostLoader);
                try {
                    host.tick();
                    throw new AssertionError("scheduler accepted owner drift");
                } catch (IllegalStateException expected) {
                    require(expected.getMessage().contains("changed the admitted owner state"));
                }
                require(later.isCancelled() && thread.getContextClassLoader() == hostLoader);
                owner.setEnabled(true);
                thread.setContextClassLoader(ownerLoader);
                try {
                    host.tick();
                    throw new AssertionError("drifted scheduler was reused");
                } catch (IllegalStateException expected) {
                    require(expected.getMessage().equals("Unadmitted tick"));
                }
            }

            public static void main(String[] args) {
                var thread = Thread.currentThread();
                var owner = new JavaPlugin();
                var host = new PaperOwnedTickScheduler(owner);
                var view = host.view();
                var trace = new ArrayList<String>();
                var skipped = new BukkitTask[1];
                var later = new BukkitTask[1];
                view.runTask(owner, () -> {
                    require(thread.getContextClassLoader() == owner.getClass().getClassLoader());
                    trace.add("first");
                    skipped[0].cancel();
                    later[0] = view.runTask(owner, () -> trace.add("later"));
                });
                skipped[0] = view.runTask(owner, () -> { throw new AssertionError("cancelled task ran"); });
                var distinct = new ClassLoader(owner.getClass().getClassLoader()) {};
                thread.setContextClassLoader(distinct);
                host.tick();
                require(thread.getContextClassLoader() == distinct);
                require(trace.equals(List.of("first")) && skipped[0].isCancelled());
                host.tick();
                require(trace.equals(List.of("first", "later")) && !later[0].isCancelled());
                thread.setContextClassLoader(owner.getClass().getClassLoader());

                var exact = new IllegalStateException("owned callback failure");
                var newPending = new BukkitTask[1];
                view.runTask(owner, () -> {
                    newPending[0] = view.runTask(owner, () -> { throw new AssertionError("new work ran"); });
                    throw exact;
                });
                var oldPending = view.runTask(owner, () -> { throw new AssertionError("old work ran"); });
                thread.setContextClassLoader(distinct);
                try {
                    host.tick();
                    throw new AssertionError("missing callback failure");
                } catch (IllegalStateException actual) {
                    require(actual == exact);
                }
                require(thread.getContextClassLoader() == distinct);
                require(oldPending.isCancelled() && newPending[0].isCancelled());
                thread.setContextClassLoader(owner.getClass().getClassLoader());
                try {
                    view.runTask(owner, () -> {});
                    throw new AssertionError("retired scheduler admitted work");
                } catch (IllegalStateException expected) {
                    require(expected != exact);
                }
                refusesDrift(true);
                refusesDrift(false);
                System.out.println("PASS: owned tick snapshot, cancellation, and failure retirement.");
                System.out.println("PASS: owned tick retires after enabled-state or context-loader drift.");
            }
        }
    """,
}
with tempfile.TemporaryDirectory(prefix="morecore-owned-tick-scheduler-") as directory:
    root = Path(directory)
    paths = []
    for name, body in sources.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")
        paths.append(path)
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-d", root,
                    here / "PaperOwnedTickScheduler.java", *paths],
                   cwd=root, env=env, check=True, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", root, "SchedulerProbe"],
                   cwd=root, env=env, check=True, timeout=30)
