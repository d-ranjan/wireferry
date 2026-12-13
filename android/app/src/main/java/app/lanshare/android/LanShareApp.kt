package app.lanshare.android

import android.app.Application

class LanShareApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Notify.createChannels(this)
    }
}
