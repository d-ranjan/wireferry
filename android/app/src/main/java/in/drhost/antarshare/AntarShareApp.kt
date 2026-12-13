package `in`.drhost.antarshare

import android.app.Application

class AntarShareApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Notify.createChannels(this)
    }
}
