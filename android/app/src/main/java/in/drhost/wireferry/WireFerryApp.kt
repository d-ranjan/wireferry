package `in`.drhost.wireferry

import android.app.Application

class WireFerryApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Notify.createChannels(this)
    }
}
