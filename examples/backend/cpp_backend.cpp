// Build from MSYS2 UCRT64 with nlohmann-json installed; see README.md.
#include <iostream>
#include <string>
#include <unordered_map>
#include <nlohmann/json.hpp>
using json = nlohmann::json;
int main() {
    std::unordered_map<std::string, json> state{{"volume", 50}, {"enabled", true}};
    std::string line;
    while (std::getline(std::cin, line)) {
        json req; std::uint64_t id = 0;
        try {
            req = json::parse(line); id = req.at("id").get<std::uint64_t>();
            if (req.at("protocol") != 1) throw std::runtime_error("Unsupported protocol version");
            const auto op = req.at("op").get<std::string>();
            if (op == "shutdown") break;
            json result;
            if (op == "get") {
                auto key = req.at("key").get<std::string>();
                if (!state.contains(key)) throw std::runtime_error("Unknown state key");
                result = state.at(key);
            } else if (op == "set") {
                auto key = req.at("key").get<std::string>();
                if (!state.contains(key)) throw std::runtime_error("Unknown state key");
                state[key] = req.at("value"); result = true;
            } else if (op == "call") {
                auto method = req.at("method").get<std::string>(); auto args = req.at("args");
                if (method == "add") result = args.at(0).get<double>() + args.at(1).get<double>();
                else if (method == "double") result = args.at(0).get<double>() * 2;
                else if (method == "get_pair") result = json::array({"NOVA", 42});
                else if (method == "describe") result = json{{"count", args.size()}, {"items", args}};
                else throw std::runtime_error("Unknown method: " + method);
            } else throw std::runtime_error("Unknown operation: " + op);
            std::cout << json{{"protocol",1},{"id",id},{"ok",true},{"result",result}} << std::endl;
        } catch (const std::exception& e) {
            std::cerr << "backend request failed: " << e.what() << '\n';
            std::cout << json{{"protocol",1},{"id",id},{"ok",false},{"error",{{"message",e.what()}}}} << std::endl;
        }
    }
}
