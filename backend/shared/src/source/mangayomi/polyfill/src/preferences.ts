
export class SharedPreferences {
    get(key: string): string {
        return sendMessage("get", JSON.stringify([key]));
    }

    getString(key: string, defaultValue?: string): string {
        return sendMessage("getString", JSON.stringify([key, defaultValue]));
    }

    setString(key: string, value: string): void {
        sendMessage("setString", JSON.stringify([key, value]));
    }
}
