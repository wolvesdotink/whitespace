import ExpoModulesCore
import Network

/// Says whether the person turned on Low Data Mode for the network in use.
public class DataSaverModule: Module {
  private let monitor = NWPathMonitor()

  public func definition() -> ModuleDefinition {
    Name("WhitespaceDataSaver")

    // The path is known from a moment after the start on.
    OnCreate { self.monitor.start(queue: DispatchQueue(label: "ink.wolves.whitespace.data-saver")) }

    OnDestroy { self.monitor.cancel() }

    Function("isOn") { self.monitor.currentPath.isConstrained }
  }
}
