package `in`.drhost.antarshare

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import uniffi.antarshare_android.Arrival
import uniffi.antarshare_android.TransferStatus
import uniffi.antarshare_android.TransferView

/** Two channels: the service's (silent) and arrivals (with sound). */
object Notify {
    const val SERVICE_ID = 1
    private const val TRANSFERS = "transfers"
    private const val ARRIVALS = "arrivals"
    /** The same, with Settings → Play a sound off. */
    private const val QUIET_ARRIVALS = "arrivals-quiet"

    fun createChannels(c: Context) {
        val nm = c.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(TRANSFERS, "Transfers", NotificationManager.IMPORTANCE_LOW)
        )
        nm.createNotificationChannel(
            NotificationChannel(ARRIVALS, "Messages and files", NotificationManager.IMPORTANCE_HIGH)
        )
        nm.createNotificationChannel(
            NotificationChannel(QUIET_ARRIVALS, "Messages and files without sound", NotificationManager.IMPORTANCE_HIGH)
                .apply {
                    setSound(null, null)
                    enableVibration(false)
                }
        )
    }

    /** With a device: opens its chat. */
    private fun openApp(c: Context, uuid: String? = null): PendingIntent = PendingIntent.getActivity(
        c, uuid?.hashCode() ?: 0,
        Intent(c, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .apply { if (uuid != null) putExtra(MainActivity.EXTRA_DEVICE, uuid) },
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    /** What the service's notification shows; posted again only when it changes. */
    data class Running(
        val title: String,
        val text: String,
        /** One line per transfer when there are several. */
        val lines: List<String>,
        /** Percent, or -1 for going without a known end; `null`: no bar. */
        val progress: Int?,
    )

    /** "Sending to Ana", the name and the PC's line ("12 MB of 40 MB  ·  9s left"). */
    fun running(transfers: List<TransferView>, name: (String) -> String): Running {
        if (transfers.isEmpty()) return Running("AntarShare", "Ready to receive", emptyList(), null)
        val done = transfers.sumOf { it.done.toLong() }
        val total = transfers.sumOf { it.total.toLong() }
        val moving = transfers.any { it.status == TransferStatus.Running }
        val progress = when {
            !moving -> null
            total > 0 -> (done * 100 / total).toInt()
            else -> -1
        }
        if (transfers.size == 1) {
            val t = transfers[0]
            val who = name(t.peerUuid)
            val title = when {
                t.incoming && t.status == TransferStatus.Waiting -> "$who wants to send you this"
                t.incoming -> "Receiving from $who"
                else -> "Sending to $who"
            }
            return Running(title, "${t.title}  ·  ${t.detail}", emptyList(), progress)
        }
        val lines = transfers.map { t ->
            val percent = if (t.status == TransferStatus.Running && t.total > 0u) {
                "${t.done.toLong() * 100 / t.total.toLong()}%"
            } else {
                t.detail
            }
            "${t.title}  ·  $percent"
        }
        return Running(
            "${transfers.size} transfers in progress",
            transfers.joinToString(", ") { it.title },
            lines,
            progress,
        )
    }

    fun service(c: Context, r: Running): Notification {
        val quit = PendingIntent.getService(
            c, 1,
            Intent(c, AntarShareService::class.java).setAction(AntarShareService.ACTION_QUIT),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val b = Notification.Builder(c, TRANSFERS)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(r.title)
            .setContentText(r.text)
            .setContentIntent(openApp(c))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .addAction(Notification.Action.Builder(null, "Quit", quit).build())
        if (r.lines.isNotEmpty()) {
            b.setStyle(Notification.InboxStyle().also { s -> r.lines.forEach { s.addLine(it) } })
        }
        if (r.progress != null) b.setProgress(100, r.progress.coerceAtLeast(0), r.progress < 0)
        return b.build()
    }

    fun updateService(c: Context, r: Running) {
        if (!allowed(c)) return
        c.getSystemService(NotificationManager::class.java).notify(SERVICE_ID, service(c, r))
    }

    /** One notification per device; a newer one replaces it. */
    fun arrival(c: Context, a: Arrival) {
        if (!allowed(c)) return
        val (uuid, title, text) = when (a) {
            is Arrival.Message -> Triple(a.uuid, a.name, a.text)
            is Arrival.Transfer -> Triple(
                a.uuid, a.name,
                if (a.waiting) "Wants to send you ${a.title}" else "Is sending you ${a.title}",
            )
            is Arrival.ContactRequest -> Triple(a.uuid, a.name, "Wants to add you to contacts")
            is Arrival.Pairing -> Triple(a.uuid, a.name, "Wants to confirm this phone")
            is Arrival.Confirmed -> return
        }
        val sound = Lan.engine?.settings()?.sound ?: true
        val b = Notification.Builder(c, if (sound) ARRIVALS else QUIET_ARRIVALS)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setContentIntent(openApp(c, uuid))
            .setAutoCancel(true)
        if (a is Arrival.Transfer && a.waiting) {
            b.addAction(decide(c, a, accept = false))
            b.addAction(decide(c, a, accept = true))
        }
        c.getSystemService(NotificationManager::class.java).notify(uuid, 0, b.build())
    }

    private fun decide(c: Context, a: Arrival.Transfer, accept: Boolean): Notification.Action {
        val intent = Intent(c, Decide::class.java)
            .putExtra(Decide.EXTRA_ID, a.id)
            .putExtra(Decide.EXTRA_DEVICE, a.uuid)
            .putExtra(Decide.EXTRA_ACCEPT, accept)
        val pending = PendingIntent.getBroadcast(
            c, "${a.id}:$accept".hashCode(), intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return Notification.Action.Builder(null, if (accept) "Accept" else "Decline", pending).build()
    }

    fun cancel(c: Context, uuid: String) {
        c.getSystemService(NotificationManager::class.java).cancel(uuid, 0)
    }

    /** Also covers Android 12, which has no notification permission to ask for. */
    private fun allowed(c: Context) =
        c.getSystemService(NotificationManager::class.java).areNotificationsEnabled()
}
