package com.imchat.android.data

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import com.imchat.android.ui.tr
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import com.imchat.android.MainActivity
import org.json.JSONObject
import kotlin.math.ceil

/**
 * 待办到期提醒：按 due_at - remind_before_min 计算触发时间，使用 AlarmManager 在应用退到后台后仍能提醒。
 */
object TaskReminderScheduler {
    private const val CHANNEL_ID = "task_reminders"
    private const val ACTION_REMIND = "com.imchat.android.action.TASK_REMIND"
    private const val PREFS = "imchat_task_reminders"

    fun sync(context: Context, tasks: List<TaskItem>, ownerKey: String = "") {
        val app = context.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val owner = ownerKey.ifBlank { "default" }
        val oldOwner = prefs.getString("owner", "").orEmpty()
        if (oldOwner != owner && (oldOwner.isNotBlank() || prefs.contains("ids"))) {
            clear(app)
        }
        val oldIds = prefs.getStringSet("ids", emptySet())?.toSet() ?: emptySet()
        val active = tasks.filter { it.status != "done" && it.dueAt != null && it.remindBeforeMin > 0 }
        val activeIds = active.map { it.id }.toSet()
        (oldIds - activeIds).forEach { cancel(app, it) }
        active.forEach { schedule(app, it) }
        prefs.edit().putStringSet("ids", activeIds).putString("owner", owner).apply()
    }

    fun clear(context: Context) {
        val app = context.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val ids = prefs.getStringSet("ids", emptySet())?.toSet() ?: emptySet()
        val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        ids.forEach { id ->
            cancelAlarm(app, id)
            runCatching { manager?.cancel(id.hashCode()) }
        }
        runCatching { manager?.cancelAll() }
        val editor = prefs.edit()
        prefs.all.keys
            .filter { it.startsWith("task_") || it.startsWith("notified_") }
            .forEach { editor.remove(it) }
        editor.remove("ids").remove("owner").apply()
    }

    fun schedule(context: Context, task: TaskItem) {
        val app = context.applicationContext
        val dueAt = task.dueAt
        if (dueAt == null || task.remindBeforeMin <= 0 || task.status == "done") {
            cancel(app, task.id)
            return
        }
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val snapshot = JSONObject().apply {
            put("title", task.title)
            put("due_at", dueAt)
            put("remind_before_min", task.remindBeforeMin)
        }
        prefs.edit().putString("task_${task.id}", snapshot.toString()).apply()

        val now = System.currentTimeMillis()
        val triggerAt = dueAt - task.remindBeforeMin * 60_000L
        if (dueAt <= now) {
            cancelAlarm(app, task.id)
            return
        }
        if (triggerAt <= now) {
            cancelAlarm(app, task.id)
            if (!isNotified(prefs, task.id, dueAt)) {
                markNotified(prefs, task.id, dueAt)
                showNotification(app, task.id)
            }
            return
        }
        scheduleAlarm(app, task.id, triggerAt)
    }

    fun cancel(context: Context, taskId: String) {
        val app = context.applicationContext
        cancelAlarm(app, taskId)
        val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        runCatching { manager?.cancel(taskId.hashCode()) }
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        prefs.edit().remove("task_$taskId").remove(notifiedKey(taskId)).apply()
    }

    private fun hasActiveSession(context: Context): Boolean =
        context.getSharedPreferences("imchat_session", Context.MODE_PRIVATE).contains("session_v2")

    fun rescheduleAll(context: Context) {
        if (!hasActiveSession(context)) {
            clear(context)
            return
        }
        val app = context.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val ids = prefs.getStringSet("ids", emptySet())?.toSet() ?: emptySet()
        ids.forEach { id ->
            val raw = prefs.getString("task_$id", null) ?: return@forEach
            runCatching {
                val obj = JSONObject(raw)
                schedule(
                    app,
                    TaskItem(
                        id = id,
                        title = obj.optString("title"),
                        dueAt = obj.optLong("due_at"),
                        remindBeforeMin = obj.optInt("remind_before_min"),
                        status = "todo",
                    ),
                )
            }
        }
    }

    fun showNotification(context: Context, taskId: String) {
        if (!hasActiveSession(context)) return
        val app = context.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val raw = prefs.getString("task_$taskId", null) ?: return
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return
        val title = obj.optString("title", tr("待办事项"))
        val dueAt = obj.optLong("due_at", 0L)
        val remainingMin = ceil((dueAt - System.currentTimeMillis()) / 60_000.0).toInt().coerceAtLeast(0)
        val text = if (remainingMin > 0) tr("「$title」将在 $remainingMin 分钟后到期") else tr("待办「$title」已到期")

        val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                tr("待办提醒"),
                NotificationManager.IMPORTANCE_HIGH,
            ).apply {
                description = tr("待办到期与提前提醒通知")
            }
            manager.createNotificationChannel(channel)
        }

        val intent = Intent(app, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra("task_id", taskId)
        }
        val pendingIntent = PendingIntent.getActivity(
            app,
            taskId.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(app, CHANNEL_ID)
        } else {
            Notification.Builder(app)
        }
        val publicVersion = builder
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle(tr("待办提醒"))
            .setContentText(tr("你有待办事项需要处理"))
            .setAutoCancel(true)
            .setContentIntent(pendingIntent)
            .setCategory(Notification.CATEGORY_REMINDER)
            .build()
        val notification = builder
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle(tr("待办提醒"))
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setAutoCancel(true)
            .setContentIntent(pendingIntent)
            .setCategory(Notification.CATEGORY_REMINDER)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)
            .build()
        runCatching { manager.notify(taskId.hashCode(), notification) }
    }

    private fun scheduleAlarm(context: Context, taskId: String, triggerAt: Long) {
        val alarmManager = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        val intent = Intent(context, TaskReminderReceiver::class.java).apply {
            action = ACTION_REMIND
            putExtra("task_id", taskId)
        }
        val pendingIntent = PendingIntent.getBroadcast(
            context,
            taskId.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val canExact = Build.VERSION.SDK_INT < Build.VERSION_CODES.S || alarmManager.canScheduleExactAlarms()
        if (canExact) {
            alarmManager.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, triggerAt, pendingIntent)
        } else {
            alarmManager.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, triggerAt, pendingIntent)
        }
    }

    private fun cancelAlarm(context: Context, taskId: String) {
        val alarmManager = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        val intent = Intent(context, TaskReminderReceiver::class.java).apply {
            action = ACTION_REMIND
            putExtra("task_id", taskId)
        }
        val pendingIntent = PendingIntent.getBroadcast(
            context,
            taskId.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        alarmManager.cancel(pendingIntent)
        pendingIntent.cancel()
    }

    private fun notifiedKey(taskId: String) = "notified_$taskId"

    private fun isNotified(prefs: android.content.SharedPreferences, taskId: String, dueAt: Long): Boolean =
        prefs.getLong(notifiedKey(taskId), -1L) == dueAt

    private fun markNotified(prefs: android.content.SharedPreferences, taskId: String, dueAt: Long) {
        prefs.edit().putLong(notifiedKey(taskId), dueAt).apply()
    }
}

class TaskReminderReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val taskId = intent.getStringExtra("task_id") ?: return
        val prefs = context.getSharedPreferences("imchat_task_reminders", Context.MODE_PRIVATE)
        val raw = prefs.getString("task_$taskId", null) ?: return
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return
        val dueAt = obj.optLong("due_at", 0L)
        if (dueAt > 0) {
            prefs.edit().putLong("notified_$taskId", dueAt).apply()
        }
        TaskReminderScheduler.showNotification(context, taskId)
    }
}

class TaskReminderBootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_BOOT_COMPLETED) {
            TaskReminderScheduler.rescheduleAll(context)
        }
    }
}
