package `in`.drhost.antarshare

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Accept or Decline pressed in an arrival's notification. */
class Decide : BroadcastReceiver() {
    override fun onReceive(c: Context, intent: Intent) {
        val id = intent.getStringExtra(EXTRA_ID) ?: return
        val uuid = intent.getStringExtra(EXTRA_DEVICE) ?: return
        // A notification left from an earlier process: its transfer is gone.
        Lan.engine?.decide(id, intent.getBooleanExtra(EXTRA_ACCEPT, false))
        Notify.cancel(c, uuid)
        Lan.refresh()
        AntarShareService.update()
    }

    companion object {
        const val EXTRA_ID = "id"
        const val EXTRA_DEVICE = "device"
        const val EXTRA_ACCEPT = "accept"
    }
}
