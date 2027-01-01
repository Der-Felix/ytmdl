// List the reference server's registered routes without starting any services.
package main

import (
	"fmt"
	"github.com/go-chi/chi/v5"
	"net/http"
	"ytdm/backend/internal/api"
	"ytdm/backend/internal/api/handlers"
	"ytdm/backend/internal/auth"
)

func main() {
	router, err := api.NewRouter(api.RouterOptions{Handlers: &handlers.Handlers{}, Auth: &auth.Service{}})
	if err != nil {
		panic(err)
	}
	err = chi.Walk(router.(chi.Routes), func(method, path string, _ http.Handler, _ ...func(http.Handler) http.Handler) error {
		fmt.Println(method, path)
		return nil
	})
	if err != nil {
		panic(err)
	}
}
